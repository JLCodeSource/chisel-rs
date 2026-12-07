//! The client's TLS setup for `wss://` (`client/client.go:119-151`).

use std::sync::Arc;

use chisel_core::tls::add_pem_certs;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};

use crate::log::info;
use chisel_core::log::Logger;

/// The `--tls-*` flags that shape the client's handshake.
#[derive(Debug, Default, Clone, Copy)]
pub struct TlsOptions<'a> {
    /// `--tls-skip-verify`: accept any server certificate.
    pub skip_verify: bool,
    /// `--tls-ca`: PEM bundle trusted instead of the system roots.
    pub ca: Option<&'a str>,
    /// `--tls-cert`: PEM client certificate chain (mutual TLS).
    pub cert: Option<&'a str>,
    /// `--tls-key`: PEM private key for `cert`.
    pub key: Option<&'a str>,
    /// `--require-pq`: offer only the hybrid post-quantum key-exchange groups.
    pub require_pq: bool,
}

/// Go's `tls.Config` assembly in `NewClient`, with its log lines and error texts.
pub fn client_config(opts: TlsOptions<'_>, log: &Logger) -> Result<Arc<ClientConfig>, String> {
    let builder = if opts.require_pq {
        ClientConfig::builder_with_provider(chisel_core::tls::pq_provider())
            .with_safe_default_protocol_versions()
            .map_err(|e| format!("tls: {e}"))?
    } else {
        ClientConfig::builder()
    };
    let builder = if opts.skip_verify {
        info!(log, "TLS verification disabled");
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAny))
    } else {
        builder.with_root_certificates(roots(opts.ca, log)?)
    };
    let config = match client_identity(opts.cert, opts.key)? {
        Some((chain, key)) => builder
            .with_client_auth_cert(chain, key)
            .map_err(|e| format!("Error loading client cert and key pair: tls: {e}"))?,
        None => builder.with_no_client_auth(),
    };
    Ok(Arc::new(config))
}

/// Go's `tls.LoadX509KeyPair` for `--tls-cert`/`--tls-key`; both or neither.
fn client_identity(
    cert: Option<&str>,
    key: Option<&str>,
) -> Result<Option<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)>, String> {
    let (cert, key) = match (
        cert.filter(|v| !v.is_empty()),
        key.filter(|v| !v.is_empty()),
    ) {
        (Some(cert), Some(key)) => (cert, key),
        (None, None) => return Ok(None),
        _ => return Err("Please specify client BOTH cert and key".into()),
    };
    chisel_core::tls::load_key_pair(cert, key)
        .map(Some)
        .map_err(|e| format!("Error loading client cert and key pair: {e}"))
}

/// `--tls-ca` if given, else the operating system's roots (Go's default).
fn roots(ca: Option<&str>, log: &Logger) -> Result<RootCertStore, String> {
    let mut roots = RootCertStore::empty();
    match ca.filter(|c| !c.is_empty()) {
        Some(path) => {
            let pem = std::fs::read(path).map_err(|_| format!("Failed to load file: {path}"))?;
            if add_pem_certs(&mut roots, &pem) == 0 {
                return Err(format!("Failed to decode PEM: {path}"));
            }
            info!(log, "TLS verification using CA {path}");
        }
        None => roots = chisel_core::tls::system_roots(),
    }
    Ok(roots)
}

/// `InsecureSkipVerify`: no chain or host name checks, but handshake signatures still verify.
#[derive(Debug)]
struct AcceptAny;

impl ServerCertVerifier for AcceptAny {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &provider().signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn provider() -> Arc<CryptoProvider> {
    CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
}

/// The client's TLS policy, pinned (crs-wwxa.10; `docs/security/crypto.md`): rustls' defaults,
/// which is TLS 1.2 and 1.3 with forward-secret AEAD suites only.
#[cfg(test)]
mod tests {
    use super::*;

    fn config(opts: TlsOptions<'_>) -> Arc<ClientConfig> {
        client_config(opts, &Logger::new("client", false, None)).unwrap()
    }

    fn suite_names(provider: &CryptoProvider) -> Vec<String> {
        provider
            .cipher_suites
            .iter()
            .map(|s| format!("{:?}", s.suite()))
            .collect()
    }

    #[test]
    fn every_offered_suite_is_forward_secret_and_authenticated() {
        let suites = suite_names(config(TlsOptions::default()).crypto_provider());
        assert!(!suites.is_empty());
        for suite in &suites {
            assert!(
                suite.starts_with("TLS13_")
                    || (suite.starts_with("TLS_ECDHE_")
                        && (suite.contains("_GCM_") || suite.contains("CHACHA20_POLY1305"))),
                "{suite}"
            );
        }
        // TLS 1.2 stays for older servers and Go parity, so both versions are on offer.
        assert!(suites.iter().any(|s| s.starts_with("TLS13_")));
        assert!(suites.iter().any(|s| s.starts_with("TLS_ECDHE_")));
    }

    /// `--tls-skip-verify` changes the certificate check only: the same suites are offered.
    #[test]
    fn skip_verify_offers_the_same_suites() {
        let strict = suite_names(config(TlsOptions::default()).crypto_provider());
        let skipping = suite_names(
            config(TlsOptions {
                skip_verify: true,
                ..TlsOptions::default()
            })
            .crypto_provider(),
        );
        assert_eq!(strict, skipping);
    }

    // ---- --require-pq (crs-nuc5) ----------------------------------------------------------

    use chisel_test_keys::TempFile;
    use rustls::pki_types::pem::PemObject;
    use rustls::{ClientConnection, NamedGroup, ServerConfig, ServerConnection};

    fn self_signed() -> (TempFile, CertificateDer<'static>, PrivateKeyDer<'static>) {
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = rcgen::CertificateParams::new(vec!["localhost".into()])
            .unwrap()
            .self_signed(&key)
            .unwrap();
        (
            TempFile::new("ca.pem", &cert.pem()),
            cert.der().clone(),
            PrivateKeyDer::from_pem_slice(key.serialize_pem().as_bytes()).unwrap(),
        )
    }

    /// A server that offers only `groups`.
    fn server_offering(
        groups: Vec<&'static dyn rustls::crypto::SupportedKxGroup>,
        cert: CertificateDer<'static>,
        key: PrivateKeyDer<'static>,
    ) -> Arc<ServerConfig> {
        let provider = CryptoProvider {
            kx_groups: groups,
            ..rustls::crypto::aws_lc_rs::default_provider()
        };
        Arc::new(
            ServerConfig::builder_with_provider(Arc::new(provider))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(vec![cert], key)
                .unwrap(),
        )
    }

    /// A whole handshake in memory: the group agreed, or the first error.
    fn handshake(
        client: Arc<ClientConfig>,
        server: Arc<ServerConfig>,
    ) -> Result<NamedGroup, String> {
        let mut client =
            ClientConnection::new(client, ServerName::try_from("localhost").unwrap()).unwrap();
        let mut server = ServerConnection::new(server).unwrap();
        for _ in 0..20 {
            let mut buf = Vec::new();
            while client.wants_write() {
                client.write_tls(&mut buf).unwrap();
            }
            let mut input = &buf[..];
            while !input.is_empty() {
                server.read_tls(&mut input).unwrap();
                server.process_new_packets().map_err(|e| e.to_string())?;
            }
            let mut buf = Vec::new();
            while server.wants_write() {
                server.write_tls(&mut buf).unwrap();
            }
            let mut input = &buf[..];
            while !input.is_empty() {
                client.read_tls(&mut input).unwrap();
                client.process_new_packets().map_err(|e| e.to_string())?;
            }
            if !client.is_handshaking() && !server.is_handshaking() {
                return Ok(client.negotiated_key_exchange_group().unwrap().name());
            }
        }
        Err("the handshake did not finish".into())
    }

    #[test]
    fn require_pq_offers_only_the_hybrid_groups() {
        let groups = |require_pq| {
            let config = config(TlsOptions {
                require_pq,
                ..TlsOptions::default()
            });
            config
                .crypto_provider()
                .kx_groups
                .iter()
                .map(|g| g.name())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            groups(true),
            [NamedGroup::X25519MLKEM768, NamedGroup::secp256r1MLKEM768]
        );
        // Off, rustls' defaults: the hybrid first, then the classical groups.
        assert_eq!(groups(false)[0], NamedGroup::X25519MLKEM768);
        assert!(groups(false).contains(&NamedGroup::X25519));
    }

    /// A client that requires PQ completes a handshake with a server that offers the hybrid,
    /// and refuses one that offers only X25519; without the switch it takes the fallback.
    #[test]
    fn require_pq_refuses_a_classical_server() {
        use rustls::crypto::aws_lc_rs::kx_group;
        let (ca, cert, key) = self_signed();
        let classical = || server_offering(vec![kx_group::X25519], cert.clone(), key.clone_key());
        let hybrid = || {
            server_offering(
                vec![kx_group::X25519MLKEM768],
                cert.clone(),
                key.clone_key(),
            )
        };
        let client = |require_pq| {
            config(TlsOptions {
                ca: Some(ca.path()),
                require_pq,
                ..TlsOptions::default()
            })
        };
        assert_eq!(
            handshake(client(true), hybrid()),
            Ok(NamedGroup::X25519MLKEM768)
        );
        assert!(handshake(client(true), classical()).is_err());
        assert_eq!(
            handshake(client(false), classical()),
            Ok(NamedGroup::X25519)
        );
    }
}
