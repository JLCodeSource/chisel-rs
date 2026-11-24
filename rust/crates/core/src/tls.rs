//! TLS configuration shared by the chisel client and server (Go's `crypto/tls` setup).

use std::io;
use std::sync::Arc;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::WebPkiClientVerifier;
use rustls::{RootCertStore, ServerConfig};

/// Go's text for a failed file operation: `open <path>: no such file or directory`.
pub fn go_io_error(op: &str, path: &str, err: &io::Error) -> String {
    let text = err.to_string();
    // Rust appends " (os error N)" and capitalises; Go prints the bare lowercase strerror.
    let text = text.split(" (os error").next().unwrap_or(&text);
    let mut chars = text.chars();
    let text = match chars.next() {
        Some(c) if err.raw_os_error().is_some() => c.to_lowercase().chain(chars).collect(),
        _ => text.to_string(),
    };
    format!("{op} {path}: {text}")
}

/// Go's `tls.LoadX509KeyPair(cert, key)` plus `addCA`, as a rustls server config
/// (`server/server_listen.go:89-106`). With `ca`, clients must present a certificate it signed.
pub fn server_config(key: &str, cert: &str, ca: Option<&str>) -> Result<Arc<ServerConfig>, String> {
    let certs = std::fs::read(cert).map_err(|e| go_io_error("open", cert, &e))?;
    let key_pem = std::fs::read(key).map_err(|e| go_io_error("open", key, &e))?;
    let chain = CertificateDer::pem_slice_iter(&certs)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    if chain.is_empty() {
        return Err("tls: failed to find any PEM data in certificate input".into());
    }
    let key = PrivateKeyDer::from_pem_slice(&key_pem)
        .map_err(|_| "tls: failed to find any PEM data in key input".to_string())?;
    let builder = ServerConfig::builder();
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

/// Go's `addCA`: one PEM bundle file, or every file in a directory.
fn load_ca_pool(ca: &str) -> Result<RootCertStore, String> {
    let meta = std::fs::metadata(ca).map_err(|e| go_io_error("stat", ca, &e))?;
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
        let added = CertificateDer::pem_slice_iter(&pem)
            .filter_map(Result::ok)
            .filter(|cert| pool.add(cert.clone()).is_ok())
            .count();
        if added == 0 {
            return Err(format!("Fail to load certificates from : {path}"));
        }
    }
    Ok(pool)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_errors_read_like_gos_path_errors() {
        let missing = std::fs::read("/definitely/not/here").unwrap_err();
        assert_eq!(
            go_io_error("open", "/definitely/not/here", &missing),
            "open /definitely/not/here: no such file or directory"
        );
    }

    #[test]
    fn io_errors_without_an_os_code_are_kept_whole() {
        let err = io::Error::other("boom");
        assert_eq!(go_io_error("open", "x", &err), "open x: boom");
    }
}
