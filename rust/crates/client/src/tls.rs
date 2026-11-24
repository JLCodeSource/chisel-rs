//! The client's TLS setup for `wss://` (`client/client.go:119-151`).

use std::sync::Arc;

use chisel_core::tls::go_io_error;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};

use crate::log::info;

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
}

/// Go's `tls.Config` assembly in `NewClient`, with its log lines and error texts.
pub fn client_config(opts: TlsOptions<'_>) -> Result<Arc<ClientConfig>, String> {
    let builder = ClientConfig::builder();
    let builder = if opts.skip_verify {
        info!("TLS verification disabled");
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAny))
    } else {
        builder.with_root_certificates(roots(opts.ca)?)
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
    let load = |e: String| format!("Error loading client cert and key pair: {e}");
    let cert_pem = std::fs::read(cert).map_err(|e| load(go_io_error("open", cert, &e)))?;
    let key_pem = std::fs::read(key).map_err(|e| load(go_io_error("open", key, &e)))?;
    let chain = CertificateDer::pem_slice_iter(&cert_pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| load(e.to_string()))?;
    if chain.is_empty() {
        return Err(load(
            "tls: failed to find any PEM data in certificate input".into(),
        ));
    }
    let key = PrivateKeyDer::from_pem_slice(&key_pem)
        .map_err(|_| load("tls: failed to find any PEM data in key input".into()))?;
    Ok(Some((chain, key)))
}

/// `--tls-ca` if given, else the operating system's roots (Go's default).
fn roots(ca: Option<&str>) -> Result<RootCertStore, String> {
    let mut roots = RootCertStore::empty();
    match ca.filter(|c| !c.is_empty()) {
        Some(path) => {
            let pem = std::fs::read(path).map_err(|_| format!("Failed to load file: {path}"))?;
            let added = CertificateDer::pem_slice_iter(&pem)
                .filter_map(Result::ok)
                .filter(|cert| roots.add(cert.clone()).is_ok())
                .count();
            if added == 0 {
                return Err(format!("Failed to decode PEM: {path}"));
            }
            info!("TLS verification using CA {path}");
        }
        None => {
            roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
        }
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
