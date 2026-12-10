//! TLS configuration shared by the chisel client and server (Go's `crypto/tls` setup).

use std::io;
use std::sync::Arc;

use rustls::client::danger::HandshakeSignatureValid;
use rustls::crypto::CryptoProvider;
use rustls::crypto::aws_lc_rs::{self, kx_group};
use rustls::pki_types::UnixTime;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::NoClientAuth;
use rustls::server::WebPkiClientVerifier;
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, RootCertStore, ServerConfig};

use crate::identities::PeerCert;

/// Go's text for a failed file operation: `open <path>: no such file or directory`.
pub fn go_io_error(op: &str, path: &str, err: &io::Error) -> String {
    format!("{op} {path}: {}", crate::errno::go_errno_text(err))
}

/// The crypto provider of `--require-pq` (crs-nuc5): rustls' aws-lc-rs defaults with only the
/// hybrid ML-KEM key-exchange groups, `X25519MLKEM768` first. The hybrids are TLS 1.3 only, so
/// a peer that offers neither fails the handshake rather than falling back to a classical
/// group or to TLS 1.2. Pure ML-KEM is left out: the hybrids keep the classical exchange as
/// well, so a flaw in the new algorithm alone does not expose a session.
pub fn pq_provider() -> Arc<CryptoProvider> {
    Arc::new(CryptoProvider {
        kx_groups: vec![kx_group::X25519MLKEM768, kx_group::SECP256R1MLKEM768],
        ..aws_lc_rs::default_provider()
    })
}

/// The name of a TLS key-exchange group, from a fixed table. The log lines name the group
/// this way, not by formatting what the connection returned, so no value derived from the
/// connection (which holds certificates) reaches a log (CodeQL `rust/cleartext-logging`).
pub fn group_label(group: rustls::NamedGroup) -> &'static str {
    use rustls::NamedGroup as G;
    match group {
        G::X25519MLKEM768 => "X25519MLKEM768",
        G::secp256r1MLKEM768 => "secp256r1MLKEM768",
        G::X25519 => "X25519",
        G::X448 => "X448",
        G::secp256r1 => "secp256r1",
        G::secp384r1 => "secp384r1",
        G::secp521r1 => "secp521r1",
        _ => "other",
    }
}

/// Go's `tls.LoadX509KeyPair(cert, key)` plus `addCA`, as a rustls server config
/// (`server/server_listen.go:89-106`). With `ca`, clients must present a certificate it signed.
/// With `require_pq`, only the hybrid post-quantum groups are offered ([`pq_provider`]).
pub fn server_config(
    key: &str,
    cert: &str,
    ca: Option<&str>,
    require_pq: bool,
) -> Result<Arc<ServerConfig>, String> {
    let trust = ca.map_or(ClientTrust::None, ClientTrust::Ca);
    server_config_trust(key, cert, trust, require_pq)
}

/// Whether a verified client certificate is one an identity lists (the pins of §11.6b); read at
/// every handshake, so an identities reload applies to the next connection.
pub type PinCheck = Arc<dyn Fn(&PeerCert) -> bool + Send + Sync>;

/// Who may present a client certificate to the server (decision 0006 §11.2, §11.6).
pub enum ClientTrust<'a> {
    /// No client certificate is asked for.
    None,
    /// The operator's `--tls-ca` (a file or directory): a certificate must chain to it, as in
    /// Go (B-083). The default.
    Ca(&'a str),
    /// These roots, and the `clientAuth` extended key usage is required: `--tls-client-roots
    /// system` passes the operating system's ([`ClientTrust::system`]).
    Roots(RootCertStore),
    /// No CA: every client must present a certificate, self-signed included, that the check
    /// accepts, and must prove it holds the key (§11.6b).
    Pins(PinCheck),
}

impl ClientTrust<'static> {
    /// The operating system's roots (`--tls-client-roots system`).
    pub fn system() -> Self {
        Self::Roots(system_roots())
    }
}

/// [`server_config`] with any [`ClientTrust`].
pub fn server_config_trust(
    key: &str,
    cert: &str,
    trust: ClientTrust<'_>,
    require_pq: bool,
) -> Result<Arc<ServerConfig>, String> {
    let (chain, key) = load_key_pair(cert, key)?;
    let builder = if require_pq {
        ServerConfig::builder_with_provider(pq_provider())
            .with_safe_default_protocol_versions()
            .map_err(|e| format!("tls: {e}"))?
    } else {
        ServerConfig::builder()
    };
    let config = builder
        .with_client_cert_verifier(client_verifier(trust)?)
        .with_single_cert(chain, key)
        .map_err(|e| format!("tls: {e}"))?;
    Ok(Arc::new(config))
}

/// The verifier for `trust`.
pub fn client_verifier(trust: ClientTrust<'_>) -> Result<Arc<dyn ClientCertVerifier>, String> {
    let webpki = |roots: RootCertStore| {
        WebPkiClientVerifier::builder(Arc::new(roots))
            .build()
            .map_err(|e| format!("tls: {e}"))
    };
    Ok(match trust {
        ClientTrust::None => Arc::new(NoClientAuth),
        ClientTrust::Ca(ca) => webpki(load_ca_pool(ca)?)?,
        ClientTrust::Roots(roots) => Arc::new(RequireClientAuthUsage(webpki(roots)?)),
        ClientTrust::Pins(pinned) => Arc::new(PinVerifier {
            pinned,
            algorithms: aws_lc_rs::default_provider().signature_verification_algorithms,
        }),
    })
}

/// Why a client certificate was refused, as rustls reports it.
fn refusal(why: &'static str) -> rustls::Error {
    #[derive(Debug)]
    struct Why(&'static str);
    impl std::fmt::Display for Why {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(self.0)
        }
    }
    impl std::error::Error for Why {}
    rustls::Error::InvalidCertificate(rustls::CertificateError::Other(rustls::OtherError(
        Arc::new(Why(why)),
    )))
}

/// A chain verifier that also insists on the `clientAuth` extended key usage: a certificate
/// with no such usage (an ordinary server certificate) is refused (§11.6a).
#[derive(Debug)]
struct RequireClientAuthUsage(Arc<dyn ClientCertVerifier>);

impl ClientCertVerifier for RequireClientAuthUsage {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        self.0.root_hint_subjects()
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        let (_, cert) = x509_parser::parse_x509_certificate(end_entity).map_err(|_| {
            rustls::Error::InvalidCertificate(rustls::CertificateError::BadEncoding)
        })?;
        let usages = cert.extended_key_usage().ok().flatten();
        if !usages.is_some_and(|u| u.value.client_auth) {
            return Err(refusal(
                "certificate lacks the client auth extended key usage",
            ));
        }
        self.0.verify_client_cert(end_entity, intermediates, now)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.0.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.0.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.supported_verify_schemes()
    }
}

/// Trust by listing (§11.6b): no chain, so a self-signed certificate is fine, but it must be
/// current, listed, and its holder must sign the handshake with the key.
struct PinVerifier {
    pinned: PinCheck,
    algorithms: rustls::crypto::WebPkiSupportedAlgorithms,
}

impl std::fmt::Debug for PinVerifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PinVerifier")
    }
}

impl ClientCertVerifier for PinVerifier {
    /// Empty: no distinguished names, so a client is not steered to a CA it lacks.
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        let bad = || rustls::Error::InvalidCertificate(rustls::CertificateError::BadEncoding);
        let (_, cert) = x509_parser::parse_x509_certificate(end_entity).map_err(|_| bad())?;
        let at = i64::try_from(now.as_secs())
            .ok()
            .and_then(|t| x509_parser::time::ASN1Time::from_timestamp(t).ok())
            .ok_or_else(bad)?;
        if !cert.validity().is_valid_at(at) {
            return Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::Expired,
            ));
        }
        let peer = PeerCert::from_der(end_entity).map_err(|_| bad())?;
        if (self.pinned)(&peer) {
            Ok(ClientCertVerified::assertion())
        } else {
            Err(refusal("certificate is not pinned by any identity"))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// Go's `tls.LoadX509KeyPair(cert, key)`: a PEM certificate chain and its private key.
pub fn load_key_pair(
    cert: &str,
    key: &str,
) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>), String> {
    let cert_pem = std::fs::read(cert).map_err(|e| go_io_error("open", cert, &e))?;
    let key_pem = std::fs::read(key).map_err(|e| go_io_error("open", key, &e))?;
    let chain = CertificateDer::pem_slice_iter(&cert_pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    if chain.is_empty() {
        return Err("tls: failed to find any PEM data in certificate input".into());
    }
    let key = PrivateKeyDer::from_pem_slice(&key_pem)
        .map_err(|_| "tls: failed to find any PEM data in key input".to_string())?;
    Ok((chain, key))
}

/// The operating system's trusted roots (`SSL_CERT_FILE`/`SSL_CERT_DIR` override), which is
/// what Go's default transport trusts.
pub fn system_roots() -> RootCertStore {
    let mut roots = RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    roots
}

/// Adds every parsable certificate in `pem` to `pool`, like Go's `AppendCertsFromPEM`;
/// returns how many were added.
pub fn add_pem_certs(pool: &mut RootCertStore, pem: &[u8]) -> usize {
    CertificateDer::pem_slice_iter(pem)
        .filter_map(Result::ok)
        .filter(|cert| pool.add(cert.clone()).is_ok())
        .count()
}

/// Go's `addCA`: one PEM bundle file, or every file in a directory.
fn load_ca_pool(ca: &str) -> Result<RootCertStore, String> {
    let meta =
        std::fs::metadata(ca).map_err(|e| go_io_error(crate::errno::go_stat_op(&e), ca, &e))?;
    let mut files = Vec::new();
    if meta.is_dir() {
        let entries = std::fs::read_dir(ca).map_err(|e| go_io_error("open", ca, &e))?;
        for entry in entries {
            files.push(entry.map_err(|e| go_io_error("readdirent", ca, &e))?.path());
        }
        files.sort();
    } else {
        files.push(ca.into());
    }
    let mut pool = RootCertStore::empty();
    for file in files {
        let path = file.to_string_lossy();
        let pem = std::fs::read(&file).map_err(|e| go_io_error("open", &path, &e))?;
        if add_pem_certs(&mut pool, &pem) == 0 {
            return Err(format!("Fail to load certificates from : {path}"));
        }
    }
    Ok(pool)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `--require-pq` (crs-nuc5): the hybrid groups and nothing else, in this order, so a peer
    /// without one fails the handshake instead of falling back to X25519 or P-256. The
    /// hybrids are TLS 1.3 only, so no TLS 1.2 handshake can succeed either.
    #[test]
    fn group_label_names_the_groups_from_a_fixed_table() {
        use rustls::NamedGroup;
        assert_eq!(group_label(NamedGroup::X25519MLKEM768), "X25519MLKEM768");
        assert_eq!(
            group_label(NamedGroup::secp256r1MLKEM768),
            "secp256r1MLKEM768"
        );
        assert_eq!(group_label(NamedGroup::X25519), "X25519");
        assert_eq!(group_label(NamedGroup::secp256r1), "secp256r1");
        assert_eq!(group_label(NamedGroup::from(0x7777)), "other");
    }

    #[test]
    fn require_pq_groups_are_pinned() {
        use rustls::NamedGroup;
        let names: Vec<NamedGroup> = pq_provider().kx_groups.iter().map(|g| g.name()).collect();
        assert_eq!(
            names,
            [NamedGroup::X25519MLKEM768, NamedGroup::secp256r1MLKEM768]
        );
    }

    // POSIX wording; Go and Windows say "The system cannot find the path specified.".
    #[cfg(unix)]
    #[test]
    fn io_errors_read_like_gos_path_errors() {
        let missing = std::fs::read("/definitely/not/here").unwrap_err();
        assert_eq!(
            go_io_error("open", "/definitely/not/here", &missing),
            "open /definitely/not/here: no such file or directory"
        );
    }

    // POSIX wording; Go and Windows say "The system cannot find the path specified.".
    #[cfg(unix)]
    #[test]
    fn key_pair_errors_name_the_missing_file() {
        let err = load_key_pair("/no/cert.pem", "/no/key.pem").unwrap_err();
        assert_eq!(err, "open /no/cert.pem: no such file or directory");
    }

    #[test]
    fn key_pair_without_pem_data_is_an_error() {
        let dir = std::env::temp_dir().join(format!("chisel-tls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let junk = dir.join("junk.pem");
        std::fs::write(&junk, "not a pem").unwrap();
        let junk = junk.to_str().unwrap();
        let err = load_key_pair(junk, junk).unwrap_err();
        assert_eq!(err, "tls: failed to find any PEM data in certificate input");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pem_without_certificates_adds_nothing() {
        let mut pool = RootCertStore::empty();
        assert_eq!(add_pem_certs(&mut pool, b"not a pem"), 0);
    }

    #[test]
    fn io_errors_without_an_os_code_are_kept_whole() {
        let err = io::Error::other("boom");
        assert_eq!(go_io_error("open", "x", &err), "open x: boom");
    }
}
