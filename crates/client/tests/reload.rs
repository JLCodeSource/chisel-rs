//! The management files reload live (crs-3j2z, docs/reload.md): the server's TLS material
//! (`--tls-cert`, `--tls-key`, `--tls-ca`) is re-read on change, new handshakes use it, and
//! sessions that are already up carry on.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chisel_client::{Client, Config};
use chisel_core::log::LogSink;
use chisel_test_keys::TempFile;
use tokio::time::timeout;

const LONG: Duration = Duration::from_secs(10);

type Lines = Arc<Mutex<Vec<String>>>;

fn capture() -> (LogSink, Lines) {
    let lines: Lines = Arc::default();
    let to = lines.clone();
    (
        LogSink::new(move |r| to.lock().unwrap().push(r.line())),
        lines,
    )
}

/// A self-signed certificate for `localhost`: its PEM, and its key's.
fn self_signed() -> (String, String) {
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec!["localhost".into()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    (cert.pem(), key.serialize_pem())
}

/// A CA and a client leaf it signs: the CA's PEM, the leaf's PEM and its key's.
fn ca_and_leaf() -> (String, String, String) {
    let ca_key = rcgen::KeyPair::generate().unwrap();
    let mut params = rcgen::CertificateParams::new(Vec::new()).unwrap();
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let ca = params.self_signed(&ca_key).unwrap();
    let issuer = rcgen::Issuer::new(params, ca_key);
    let leaf_key = rcgen::KeyPair::generate().unwrap();
    let leaf = rcgen::CertificateParams::new(vec!["client".into()])
        .unwrap()
        .signed_by(&leaf_key, &issuer)
        .unwrap();
    (ca.pem(), leaf.pem(), leaf_key.serialize_pem())
}

fn server_with(
    cert: &TempFile,
    key: &TempFile,
    ca: Option<&TempFile>,
) -> (chisel_server::Config, Lines) {
    let (sink, lines) = capture();
    let mut config = chisel_server::Config::default();
    config.key_seed = "reload-test".into();
    config.extended = true;
    config.log = Some(sink);
    config.tls.cert = cert.path().into();
    config.tls.key = key.path().into();
    if let Some(ca) = ca {
        config.tls.ca = ca.path().into();
    }
    (config, lines)
}

/// A client that trusts only `trusted` (PEM), optionally with a client certificate.
async fn connect(
    server: &chisel_server::Server,
    trusted: &str,
    client_cert: Option<(&str, &str)>,
) -> Option<Client> {
    let trust = TempFile::new("trust.pem", trusted);
    let port = server.local_addr().unwrap().port();
    let mut config = Config::default();
    config.server = format!("https://localhost:{port}");
    config.extended = true;
    config.max_retry_count = Some(0);
    config.fingerprint = server.fingerprint().to_owned();
    config.tls.ca = trust.path().into();
    let own;
    if let Some((cert, key)) = client_cert {
        own = (
            TempFile::new("client.pem", cert),
            TempFile::new("client-key.pem", key),
        );
        config.tls.cert = own.0.path().into();
        config.tls.key = own.1.path().into();
    }
    let client = Client::new(config).unwrap();
    client.start().await.ok()?;
    match timeout(LONG, client.ready()).await {
        Ok(true) => Some(client),
        _ => {
            client.close();
            None
        }
    }
}

/// Retry `attempt` until it holds or `LONG` passes.
async fn eventually<F: std::future::Future<Output = bool>>(mut attempt: impl FnMut() -> F) {
    timeout(LONG, async {
        while !attempt().await {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("the file was reloaded");
}

/// B-391: a new certificate and key on disk serve the next handshake; a session already up
/// carries on, and a pair that does not load changes nothing and is logged.
#[tokio::test]
async fn the_servers_certificate_and_key_reload_live() {
    let (cert_a, key_a) = self_signed();
    let (cert_b, key_b) = self_signed();
    let (cert, key) = (
        TempFile::new("cert.pem", &cert_a),
        TempFile::new("key.pem", &key_a),
    );
    let (config, lines) = server_with(&cert, &key, None);
    let server = chisel_server::Server::new(config).unwrap();
    server.start("127.0.0.1", "0").await.unwrap();
    let first = connect(&server, &cert_a, None).await.expect("A serves A");
    assert!(connect(&server, &cert_b, None).await.is_none(), "not B yet");
    // A pair that does not load keeps A.
    std::fs::write(cert.path(), "not a certificate").unwrap();
    eventually(|| async {
        lines
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("Failed to reload the TLS"))
    })
    .await;
    assert!(connect(&server, &cert_a, None).await.is_some(), "kept A");
    // Both files change, in turn: the pair is B's once both are.
    std::fs::write(key.path(), &key_b).unwrap();
    std::fs::write(cert.path(), &cert_b).unwrap();
    eventually(|| async { connect(&server, &cert_b, None).await.is_some() }).await;
    assert!(
        connect(&server, &cert_a, None).await.is_none(),
        "no longer A"
    );
    first.close();
}

/// B-391: the client-certificate CA reloads too: the next handshake accepts what the new
/// bundle signed, and refuses what only the old one did.
#[tokio::test]
async fn the_servers_client_ca_reloads_live() {
    let (cert_s, key_s) = self_signed();
    let (ca1, leaf1, leaf1_key) = ca_and_leaf();
    let (ca2, leaf2, leaf2_key) = ca_and_leaf();
    let (cert, key, ca) = (
        TempFile::new("cert.pem", &cert_s),
        TempFile::new("key.pem", &key_s),
        TempFile::new("ca.pem", &ca1),
    );
    let (config, _) = server_with(&cert, &key, Some(&ca));
    let server = chisel_server::Server::new(config).unwrap();
    server.start("127.0.0.1", "0").await.unwrap();
    let one = connect(&server, &cert_s, Some((&leaf1, &leaf1_key))).await;
    assert!(one.is_some(), "CA1 signed leaf 1");
    assert!(
        connect(&server, &cert_s, Some((&leaf2, &leaf2_key)))
            .await
            .is_none()
    );
    std::fs::write(ca.path(), &ca2).unwrap();
    eventually(|| async {
        connect(&server, &cert_s, Some((&leaf2, &leaf2_key)))
            .await
            .is_some()
    })
    .await;
    assert!(
        connect(&server, &cert_s, Some((&leaf1, &leaf1_key)))
            .await
            .is_none(),
        "CA2 did not sign leaf 1"
    );
    one.unwrap().close();
}
