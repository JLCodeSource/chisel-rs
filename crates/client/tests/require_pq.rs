//! `--require-pq` and the negotiated key exchange (crs-nuc5): the library's `require_pq`
//! restricts what a client and a server offer, the agreed SSH key exchange and TLS group are
//! logged at connect and shown by `Client::negotiated`, and a peer without post-quantum key
//! exchange is refused with a clear error when the switch is on.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chisel_client::{Client, Config};
use chisel_core::log::LogSink;
use chisel_test_keys::TempFile;
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;
use tokio::time::timeout;

const LONG: Duration = Duration::from_secs(10);
const HYBRID: &str = "mlkem768x25519-sha256";

type Lines = Arc<Mutex<Vec<String>>>;

fn capture() -> (LogSink, Lines) {
    let lines: Lines = Arc::default();
    let to = lines.clone();
    (
        LogSink::new(move |r| to.lock().unwrap().push(r.line())),
        lines,
    )
}

fn said(lines: &Lines, text: &str) -> bool {
    lines.lock().unwrap().iter().any(|l| l.contains(text))
}

/// A certificate for `localhost`: its PEM files, for the server and for the client's CA.
fn self_signed() -> (TempFile, TempFile) {
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec!["localhost".into()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    (
        TempFile::new("cert.pem", &cert.pem()),
        TempFile::new("key.pem", &key.serialize_pem()),
    )
}

struct Pair {
    client: Client,
    client_log: Lines,
    server_log: Lines,
    _server: chisel_server::Server,
}

/// A connected extended client and server; `tls` serves and verifies a certificate.
async fn connected(require_pq: bool, tls: bool) -> Pair {
    let (server_sink, server_log) = capture();
    let (client_sink, client_log) = capture();
    let (ca_file, key) = self_signed();
    let mut sconfig = chisel_server::Config::default();
    sconfig.key_seed = "require-pq-test".into();
    sconfig.extended = true;
    sconfig.require_pq = require_pq;
    sconfig.log = Some(server_sink);
    if tls {
        sconfig.tls.cert = ca_file.path().into();
        sconfig.tls.key = key.path().into();
    }
    let server = chisel_server::Server::new(sconfig).unwrap();
    server.start("127.0.0.1", "0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    let mut config = Config::default();
    config.server = format!("{}://localhost:{port}", if tls { "https" } else { "http" });
    config.extended = true;
    config.require_pq = require_pq;
    config.log = Some(client_sink);
    config.max_retry_count = Some(0);
    config.fingerprint = server.fingerprint().to_owned();
    if tls {
        config.tls.ca = ca_file.path().into();
    }
    let client = Client::new(config).unwrap();
    client.start().await.unwrap();
    assert!(timeout(LONG, client.ready()).await.unwrap());
    Pair {
        client,
        client_log,
        server_log,
        _server: server,
    }
}

#[tokio::test]
async fn the_negotiated_ssh_key_exchange_is_logged_and_in_the_clients_state() {
    let p = connected(false, false).await;
    let got = p.client.negotiated().unwrap();
    assert_eq!(
        (got.ssh_kex.as_str(), got.tls_group.as_deref()),
        (HYBRID, None)
    );
    assert!(got.post_quantum());
    assert!(said(&p.client_log, &format!("SSH key exchange: {HYBRID}")));
    assert!(said(&p.server_log, &format!("SSH key exchange: {HYBRID}")));
    p.client.close();
    timeout(LONG, p.client.wait()).await.unwrap().unwrap();
    assert_eq!(
        p.client.negotiated(),
        None,
        "nothing is negotiated once closed"
    );
}

#[tokio::test]
async fn the_negotiated_tls_group_is_logged_on_both_sides() {
    let p = connected(false, true).await;
    let got = p.client.negotiated().unwrap();
    assert_eq!(got.ssh_kex, HYBRID);
    assert_eq!(got.tls_group.as_deref(), Some("X25519MLKEM768"));
    assert!(said(
        &p.client_log,
        "TLS key exchange group: X25519MLKEM768"
    ));
    assert!(said(
        &p.server_log,
        "TLS key exchange group: X25519MLKEM768"
    ));
}

/// Both ends requiring PQ is a working configuration, over TLS too.
#[tokio::test]
async fn require_pq_on_both_ends_connects_with_the_hybrids() {
    let p = connected(true, true).await;
    let got = p.client.negotiated().unwrap();
    assert_eq!(got.ssh_kex, HYBRID);
    assert_eq!(got.tls_group.as_deref(), Some("X25519MLKEM768"));
}

/// A WebSocket server that runs an SSH server offering only curve25519: no ML-KEM.
async fn classical_server() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if tcp.read_exact(&mut byte).await.is_err() {
                        return;
                    }
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let key = head
                    .lines()
                    .find_map(|l| l.strip_prefix("Sec-WebSocket-Key: "))
                    .unwrap_or_default()
                    .to_owned();
                let ws = chisel_tunnel::ws_accept(tcp, &key, 0).await.unwrap();
                let host = chisel_core::keys::PrivateKey::from_seed(b"classical").host_key();
                let preferred = russh::Preferred {
                    kex: std::borrow::Cow::Borrowed(&[
                        russh::kex::CURVE25519,
                        russh::kex::EXTENSION_SUPPORT_AS_SERVER,
                        russh::kex::EXTENSION_OPENSSH_STRICT_KEX_AS_SERVER,
                    ]),
                    ..chisel_tunnel::ssh::preferred()
                };
                let config = Arc::new(russh::server::Config {
                    server_id: russh::SshId::Standard("SSH-chisel-v3-server".into()),
                    keys: vec![host.ssh_key().clone()],
                    preferred,
                    ..Default::default()
                });
                struct Host;
                impl russh::server::Handler for Host {
                    type Error = russh::Error;
                }
                if let Ok(session) = russh::server::run_stream(config, ws, Host).await {
                    let _ = session.await;
                }
            });
        }
    });
    port
}

/// Without the switch a client falls back to the classical exchange; with it, the handshake
/// fails and says why.
#[tokio::test]
async fn require_pq_refuses_a_server_without_post_quantum_key_exchange() {
    let port = classical_server().await;
    let attempt = |require_pq: bool| {
        let (sink, lines) = capture();
        let mut config = Config::default();
        config.server = format!("127.0.0.1:{port}");
        config.require_pq = require_pq;
        config.verbose = true;
        config.log = Some(sink);
        config.max_retry_count = Some(0);
        (Client::new(config).unwrap(), lines)
    };
    // The stand-in server answers no `config`, so the connection never gets as far as ready:
    // the key exchange is what the log shows.
    let (client, lines) = attempt(false);
    client.start().await.unwrap();
    timeout(LONG, async {
        while !said(&lines, "SSH key exchange: curve25519-sha256") {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("without the switch the client falls back to curve25519");
    client.close();

    let (client, lines) = attempt(true);
    client.start().await.unwrap();
    assert!(timeout(LONG, client.wait()).await.unwrap().is_err());
    let log = lines.lock().unwrap().join("\n");
    assert!(log.contains("ssh: handshake failed"), "{log}");
    assert!(log.contains("No common Kex algorithm"), "{log}");
    assert!(
        log.contains("(--require-pq: the server offers no post-quantum key exchange)"),
        "{log}"
    );
    assert_eq!(client.negotiated(), None);
}
