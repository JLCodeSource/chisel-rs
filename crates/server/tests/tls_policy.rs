//! The server's TLS policy, pinned (crs-wwxa.10; `docs/security/crypto.md`): rustls' defaults,
//! TLS 1.2 and 1.3 with forward-secret AEAD suites only. Client certificates (`--tls-ca`)
//! are covered by the conformance suite (B-083).

use chisel_core::tls::server_config;
use chisel_test_keys::TempFile;
use rcgen::{CertificateParams, KeyPair};

fn self_signed() -> (TempFile, TempFile) {
    let key = KeyPair::generate().unwrap();
    let cert = CertificateParams::new(vec!["localhost".into()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    (
        TempFile::new("cert.pem", &cert.pem()),
        TempFile::new("key.pem", &key.serialize_pem()),
    )
}

#[test]
fn every_offered_suite_is_forward_secret_and_authenticated() {
    let (cert, key) = self_signed();
    let config = server_config(key.path(), cert.path(), None, false).unwrap();
    let suites: Vec<String> = config
        .crypto_provider()
        .cipher_suites
        .iter()
        .map(|s| format!("{:?}", s.suite()))
        .collect();
    assert!(!suites.is_empty());
    for suite in &suites {
        assert!(
            suite.starts_with("TLS13_")
                || (suite.starts_with("TLS_ECDHE_")
                    && (suite.contains("_GCM_") || suite.contains("CHACHA20_POLY1305"))),
            "{suite}"
        );
    }
}

// ---- --require-pq (crs-nuc5) ---------------------------------------------------------------

use std::sync::Arc;

use tokio_rustls::rustls::crypto::{CryptoProvider, aws_lc_rs};
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, pem::PemObject};
use tokio_rustls::rustls::{
    ClientConfig, ClientConnection, NamedGroup, RootCertStore, ServerConfig, ServerConnection,
};

/// A client that trusts `cert` and offers only `groups`.
fn client_offering(
    cert: &TempFile,
    groups: Vec<&'static dyn tokio_rustls::rustls::crypto::SupportedKxGroup>,
) -> Arc<ClientConfig> {
    let provider = CryptoProvider {
        kx_groups: groups,
        ..aws_lc_rs::default_provider()
    };
    let mut roots = RootCertStore::empty();
    let pem = std::fs::read(cert.path()).unwrap();
    for der in CertificateDer::pem_slice_iter(&pem) {
        roots.add(der.unwrap()).unwrap();
    }
    Arc::new(
        ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    )
}

/// A whole TLS handshake in memory: the group agreed, or the first error.
fn handshake(server: Arc<ServerConfig>, client: Arc<ClientConfig>) -> Result<NamedGroup, String> {
    let mut server = ServerConnection::new(server).unwrap();
    let name = ServerName::try_from("localhost").unwrap();
    let mut client = ClientConnection::new(client, name).unwrap();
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
fn require_pq_server_offers_only_the_hybrid_groups() {
    let (cert, key) = self_signed();
    let config = server_config(key.path(), cert.path(), None, true).unwrap();
    let names: Vec<NamedGroup> = config
        .crypto_provider()
        .kx_groups
        .iter()
        .map(|g| g.name())
        .collect();
    assert_eq!(
        names,
        [NamedGroup::X25519MLKEM768, NamedGroup::secp256r1MLKEM768]
    );
}

/// A server that requires PQ completes a handshake with a client that offers the hybrid, and
/// refuses one that offers only X25519 or P-256; without the switch the same classical client
/// is served, which is the fallback the switch ends.
#[test]
fn require_pq_refuses_a_classical_client() {
    let (cert, key) = self_signed();
    let classical = || {
        client_offering(
            &cert,
            vec![aws_lc_rs::kx_group::X25519, aws_lc_rs::kx_group::SECP256R1],
        )
    };
    let hybrid = || client_offering(&cert, vec![aws_lc_rs::kx_group::X25519MLKEM768]);
    let strict = server_config(key.path(), cert.path(), None, true).unwrap();
    let lax = server_config(key.path(), cert.path(), None, false).unwrap();
    assert_eq!(
        handshake(strict.clone(), hybrid()),
        Ok(NamedGroup::X25519MLKEM768)
    );
    assert!(handshake(strict, classical()).is_err());
    assert_eq!(
        handshake(lax.clone(), hybrid()),
        Ok(NamedGroup::X25519MLKEM768)
    );
    assert_eq!(handshake(lax, classical()), Ok(NamedGroup::X25519));
}
