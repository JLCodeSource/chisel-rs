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
    let config = server_config(key.path(), cert.path(), None).unwrap();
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
