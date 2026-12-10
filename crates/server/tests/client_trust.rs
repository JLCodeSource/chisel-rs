//! Who a server trusts to present a client certificate (decision 0006 §11.2, §11.6a, §11.6b;
//! crs-d222 slice 2): the operator's `--tls-ca`, the system roots as an opt-in, and pinned
//! certificates that need no CA. Every case is a real TLS handshake in memory.

use std::sync::Arc;

use chisel_core::identities::{CertBinding, PeerCert};
use chisel_core::tls::{ClientTrust, client_verifier, server_config_trust};
use chisel_test_keys::TempFile;
use chisel_test_keys::tls_handshake as handshake;
use rcgen::{
    BasicConstraints, CertificateParams, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    date_time_ymd,
};
use tokio_rustls::rustls::client::ResolvesClientCert;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio_rustls::rustls::sign::CertifiedKey;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};

/// A certificate and the key that signs for it.
struct Cert {
    der: CertificateDer<'static>,
    key: KeyPair,
}

impl Cert {
    fn peer(&self) -> PeerCert {
        PeerCert::from_der(&self.der).unwrap()
    }
}

fn params(dns: &str, usages: &[ExtendedKeyUsagePurpose]) -> CertificateParams {
    let mut params = CertificateParams::new(vec![dns.into()]).unwrap();
    params.extended_key_usages = usages.to_vec();
    params
}

fn self_signed(dns: &str, usages: &[ExtendedKeyUsagePurpose]) -> Cert {
    let key = KeyPair::generate().unwrap();
    let der = params(dns, usages).self_signed(&key).unwrap().der().clone();
    Cert { der, key }
}

/// A CA, and leaves it signs.
struct Ca {
    cert: Cert,
    issuer: Issuer<'static, KeyPair>,
}

impl Ca {
    fn new() -> Ca {
        let key = KeyPair::generate().unwrap();
        let mut p = CertificateParams::new(vec![]).unwrap();
        p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let der = p.self_signed(&key).unwrap().der().clone();
        let issuer = Issuer::new(
            p,
            KeyPair::try_from(key.serialize_der().as_slice()).unwrap(),
        );
        Ca {
            cert: Cert { der, key },
            issuer,
        }
    }

    fn issue(&self, dns: &str, usages: &[ExtendedKeyUsagePurpose]) -> Cert {
        let key = KeyPair::generate().unwrap();
        let der = params(dns, usages)
            .signed_by(&key, &self.issuer)
            .unwrap()
            .der()
            .clone();
        Cert { der, key }
    }

    fn roots(&self) -> RootCertStore {
        let mut roots = RootCertStore::empty();
        roots.add(self.cert.der.clone()).unwrap();
        roots
    }

    fn pem_file(&self) -> TempFile {
        TempFile::new("ca.pem", &pem(&self.cert.der))
    }
}

fn pem(der: &CertificateDer<'_>) -> String {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(der.as_ref());
    let lines: Vec<&str> = b64
        .as_bytes()
        .chunks(64)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect();
    format!(
        "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
        lines.join("\n")
    )
}

/// The server's own certificate, as files, and the root a client trusts it by.
struct Server {
    cert: TempFile,
    key: TempFile,
    der: CertificateDer<'static>,
}

impl Server {
    fn new() -> Server {
        let c = self_signed("localhost", &[ExtendedKeyUsagePurpose::ServerAuth]);
        Server {
            cert: TempFile::new("server.pem", &pem(&c.der)),
            key: TempFile::new("server-key.pem", &c.key.serialize_pem()),
            der: c.der,
        }
    }

    fn config(&self, trust: ClientTrust<'_>) -> Arc<tokio_rustls::rustls::ServerConfig> {
        server_config_trust(self.key.path(), self.cert.path(), trust, false).unwrap()
    }

    fn client(
        &self,
    ) -> tokio_rustls::rustls::ConfigBuilder<
        ClientConfig,
        tokio_rustls::rustls::client::WantsClientCert,
    > {
        let mut roots = RootCertStore::empty();
        roots.add(self.der.clone()).unwrap();
        ClientConfig::builder().with_root_certificates(roots)
    }

    /// A client presenting `cert` (signing with its own key).
    fn client_with(&self, cert: &Cert) -> Arc<ClientConfig> {
        let key = PrivateKeyDer::try_from(cert.key.serialize_der()).unwrap();
        Arc::new(
            self.client()
                .with_client_auth_cert(vec![cert.der.clone()], key)
                .unwrap(),
        )
    }

    fn client_without_cert(&self) -> Arc<ClientConfig> {
        Arc::new(self.client().with_no_client_auth())
    }
}

/// Presents `cert`'s chain but signs with `key`: a copied certificate without its private key.
#[derive(Debug)]
struct Impostor(Arc<CertifiedKey>);

impl ResolvesClientCert for Impostor {
    fn resolve(
        &self,
        _: &[&[u8]],
        _: &[tokio_rustls::rustls::SignatureScheme],
    ) -> Option<Arc<CertifiedKey>> {
        Some(self.0.clone())
    }

    fn has_certs(&self) -> bool {
        true
    }
}

fn pins(bindings: Vec<CertBinding>) -> ClientTrust<'static> {
    ClientTrust::Pins(Arc::new(move |cert: &PeerCert| {
        bindings.iter().any(|b| b.matches(cert))
    }))
}

const CLIENT: &[ExtendedKeyUsagePurpose] = &[ExtendedKeyUsagePurpose::ClientAuth];

// ---- pins (§11.6b) -------------------------------------------------------------------------

/// A self-signed certificate whose fingerprint is listed gets in: the pin is the trust.
#[test]
fn a_pinned_self_signed_certificate_is_accepted() {
    let server = Server::new();
    let alice = self_signed("alice.example", CLIENT);
    let config = server.config(pins(vec![CertBinding::Fingerprint(
        alice.peer().fingerprint,
    )]));
    assert!(handshake(server.client_with(&alice), config).is_ok());
}

#[test]
fn an_unpinned_certificate_fails_the_handshake() {
    let server = Server::new();
    let (alice, mallory) = (
        self_signed("alice.example", CLIENT),
        self_signed("mallory.example", CLIENT),
    );
    let config = server.config(pins(vec![CertBinding::Fingerprint(
        alice.peer().fingerprint,
    )]));
    let err = handshake(server.client_with(&mallory), config).unwrap_err();
    assert!(
        err.to_lowercase().contains("certificate") || err.contains("pin"),
        "{err}"
    );
}

#[test]
fn a_pin_server_refuses_a_client_with_no_certificate() {
    let server = Server::new();
    let alice = self_signed("alice.example", CLIENT);
    let config = server.config(pins(vec![CertBinding::Fingerprint(
        alice.peer().fingerprint,
    )]));
    assert!(handshake(server.client_without_cert(), config).is_err());
}

/// A pin names a certificate, so a client must hold its private key: the TLS 1.3
/// CertificateVerify is still checked. A copy of the certificate signed with another key fails.
#[test]
fn a_pinned_certificate_without_its_key_fails() {
    let server = Server::new();
    let alice = self_signed("alice.example", CLIENT);
    let other = KeyPair::generate().unwrap();
    let signing = aws_lc_rs::sign::any_supported_type(
        &PrivateKeyDer::try_from(other.serialize_der()).unwrap(),
    )
    .unwrap();
    let resolver = Impostor(Arc::new(CertifiedKey::new(
        vec![alice.der.clone()],
        signing,
    )));
    let client = Arc::new(
        server
            .client()
            .with_client_cert_resolver(Arc::new(resolver)),
    );
    let config = server.config(pins(vec![CertBinding::Fingerprint(
        alice.peer().fingerprint,
    )]));
    assert!(handshake(client, config).is_err());
}

/// An SPKI pin survives a renewal that keeps the key.
#[test]
fn an_spki_pin_matches_a_renewed_certificate_with_the_same_key() {
    let server = Server::new();
    let first = self_signed("alice.example", CLIENT);
    let spki = first.peer().spki;
    let renewed = Cert {
        der: params("alice.example", CLIENT)
            .self_signed(&first.key)
            .unwrap()
            .der()
            .clone(),
        key: KeyPair::try_from(first.key.serialize_der().as_slice()).unwrap(),
    };
    assert_ne!(renewed.peer().fingerprint, first.peer().fingerprint);
    let config = server.config(pins(vec![CertBinding::Spki(spki)]));
    assert!(handshake(server.client_with(&first), config.clone()).is_ok());
    assert!(handshake(server.client_with(&renewed), config).is_ok());
}

/// An expired certificate fails even when pinned: short-lived certificates rely on expiry.
#[test]
fn an_expired_pinned_certificate_fails() {
    let server = Server::new();
    let mut p = params("alice.example", CLIENT);
    p.not_before = date_time_ymd(2020, 1, 1);
    p.not_after = date_time_ymd(2020, 1, 2);
    let key = KeyPair::generate().unwrap();
    let alice = Cert {
        der: p.self_signed(&key).unwrap().der().clone(),
        key,
    };
    let config = server.config(pins(vec![CertBinding::Fingerprint(
        alice.peer().fingerprint,
    )]));
    assert!(handshake(server.client_with(&alice), config).is_err());
}

/// §11.6b: the CertificateRequest names no CA, so a client is not steered to one it lacks.
#[test]
fn a_pin_verifier_names_no_ca_in_its_request() {
    let verifier = client_verifier(pins(vec![])).unwrap();
    assert!(verifier.root_hint_subjects().is_empty());
    assert!(verifier.client_auth_mandatory());
    assert!(!verifier.supported_verify_schemes().is_empty());
}

// ---- --tls-ca (default) ------------------------------------------------------------------

/// With a CA, a certificate must chain to it (B-083), as Go requires; a pin-less certificate
/// from another CA, or a self-signed one, is refused.
#[test]
fn a_ca_server_accepts_only_certificates_chaining_to_it() {
    let server = Server::new();
    let (ca, other) = (Ca::new(), Ca::new());
    let file = ca.pem_file();
    let config = server.config(ClientTrust::Ca(file.path()));
    assert!(
        handshake(
            server.client_with(&ca.issue("a.example", CLIENT)),
            config.clone()
        )
        .is_ok()
    );
    assert!(
        handshake(
            server.client_with(&other.issue("a.example", CLIENT)),
            config.clone()
        )
        .is_err()
    );
    assert!(
        handshake(
            server.client_with(&self_signed("a.example", CLIENT)),
            config
        )
        .is_err()
    );
}

// ---- --tls-client-roots system (§11.6a) ----------------------------------------------------

/// The system roots are an opt-in, and a certificate must carry the clientAuth usage: one with
/// none, or with serverAuth only (a plain server certificate), is refused at the handshake.
#[test]
fn system_roots_need_the_client_auth_usage() {
    let server = Server::new();
    let ca = Ca::new();
    let config = server.config(ClientTrust::Roots(ca.roots()));
    let ok = ca.issue("a.example", CLIENT);
    let none = ca.issue("a.example", &[]);
    let server_only = ca.issue("a.example", &[ExtendedKeyUsagePurpose::ServerAuth]);
    assert!(handshake(server.client_with(&ok), config.clone()).is_ok());
    for (cert, why) in [(none, "no usage"), (server_only, "serverAuth only")] {
        let err = handshake(server.client_with(&cert), config.clone()).unwrap_err();
        assert!(
            err.contains("client auth") || err.to_lowercase().contains("usage"),
            "{why}: {err}"
        );
    }
}

#[test]
fn system_roots_still_refuse_a_certificate_from_an_unknown_ca() {
    let server = Server::new();
    let (ca, other) = (Ca::new(), Ca::new());
    let config = server.config(ClientTrust::Roots(ca.roots()));
    assert!(
        handshake(
            server.client_with(&other.issue("a.example", CLIENT)),
            config
        )
        .is_err()
    );
}

#[test]
fn no_trust_means_no_client_certificate_is_asked_for() {
    let server = Server::new();
    let config = server.config(ClientTrust::None);
    assert!(handshake(server.client_without_cert(), config).is_ok());
}
