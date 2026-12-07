//! TLS configuration shared by the chisel client and server (Go's `crypto/tls` setup).

use std::io;
use std::sync::Arc;

use rustls::crypto::CryptoProvider;
use rustls::crypto::aws_lc_rs::{self, kx_group};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::WebPkiClientVerifier;
use rustls::{RootCertStore, ServerConfig};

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
    let (chain, key) = load_key_pair(cert, key)?;
    let builder = if require_pq {
        ServerConfig::builder_with_provider(pq_provider())
            .with_safe_default_protocol_versions()
            .map_err(|e| format!("tls: {e}"))?
    } else {
        ServerConfig::builder()
    };
    let builder = match ca {
        Some(ca) => {
            let roots = Arc::new(load_ca_pool(ca)?);
            let verifier = WebPkiClientVerifier::builder(roots)
                .build()
                .map_err(|e| format!("tls: {e}"))?;
            builder.with_client_cert_verifier(verifier)
        }
        None => builder.with_no_client_auth(),
    };
    let config = builder
        .with_single_cert(chain, key)
        .map_err(|e| format!("tls: {e}"))?;
    Ok(Arc::new(config))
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
