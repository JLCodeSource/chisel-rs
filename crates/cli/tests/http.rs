//! The server's plain-HTTP surface (`server/server_handler.go:19-53`) and `--backend`.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A free port. The check-then-bind gap is real on a busy machine (other test suites also
/// grab ports), so [`start`] retries when the server dies at bind time.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Starts are serialised: with two servers racing for one just-released port, a test could
/// probe the other test's server and then lose it when that test finishes.
fn start(extra: &[&str]) -> (Server, u16) {
    start_with_env(extra, &[])
}

fn start_with_env(extra: &[&str], env: &[(&str, &str)]) -> (Server, u16) {
    static STARTING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one_at_a_time = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    for _ in 0..10 {
        let port = free_port();
        if let Some(server) = try_start_on(port, extra, env) {
            return (server, port);
        }
    }
    panic!("could not start a server");
}

/// Spawns a server on `port`; `None` when it died at bind time.
fn try_start_on(port: u16, extra: &[&str], env: &[(&str, &str)]) -> Option<Server> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_chisel"))
        .args(["server", "--host", "127.0.0.1", "--port", &port.to_string()])
        .args(extra)
        .envs(env.iter().copied())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if child.try_wait().unwrap().is_some() {
            return None; // lost the port to someone else: pick another
        }
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Some(Server(child));
        }
        assert!(Instant::now() < deadline, "server never listened");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Regression for the flaky `ConnectionRefused` / empty responses: when something else owns
/// the port, the readiness probe connects to *that* listener, so the helper reported a server
/// that had already died of EADDRINUSE. Another test's backend that just bound the port the
/// kernel handed back is exactly such a listener.
#[test]
fn a_foreign_listener_on_the_port_is_not_mistaken_for_the_server() {
    let decoy = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = decoy.local_addr().unwrap().port();
    assert!(
        try_start_on(port, &[], &[]).is_none(),
        "reported a server on port {port}, which another listener owns"
    );
}

/// Sends `request` and returns the whole response (the server closes after one).
fn raw(port: u16, request: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(request.as_bytes()).unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}

fn get(port: u16, path: &str) -> String {
    raw(
        port,
        &format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"),
    )
}

fn status_and_body(resp: &str) -> (&str, &str) {
    let (head, body) = resp.split_once("\r\n\r\n").unwrap_or((resp, ""));
    (head.lines().next().unwrap_or(""), body)
}

#[test]
fn health_is_ok() {
    let (_s, port) = start(&[]);
    let resp = get(port, "/health");
    let (status, body) = status_and_body(&resp);
    assert!(status.contains("200"), "{status}");
    assert_eq!(body, "OK\n");
}

#[test]
fn version_is_bare_build_version() {
    let (_s, port) = start(&[]);
    let resp = get(port, "/version");
    let (status, body) = status_and_body(&resp);
    assert!(status.contains("200"), "{status}");
    assert_eq!(body, "0.0.0-src");
}

#[test]
fn unknown_paths_are_404_not_found() {
    let (_s, port) = start(&[]);
    for path in ["/", "/nope", "/health/", "/version/x"] {
        let resp = get(port, path);
        let (status, body) = status_and_body(&resp);
        assert!(status.contains("404"), "{path}: {status}");
        assert_eq!(body, "Not found", "{path}");
    }
}

#[test]
fn other_websocket_subprotocol_falls_through_to_routes() {
    let (_s, port) = start(&[]);
    let req = |path: &str| {
        format!(
            "GET {path} HTTP/1.1\r\nHost: x\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
             Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Protocol: other\r\n\r\n"
        )
    };
    let resp = raw(port, &req("/health"));
    let (status, body) = status_and_body(&resp);
    assert!(status.contains("200"), "{status}");
    assert_eq!(body, "OK\n");
    assert!(raw(port, &req("/nope")).contains("404"));
}

/// A one-shot backend that echoes the request line and Host header.
fn backend() -> (u16, std::thread::JoinHandle<()>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let h = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut c, _) = l.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = c.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            let target = req.split_whitespace().nth(1).unwrap_or("").to_owned();
            let host = req
                .lines()
                .find_map(|l| l.strip_prefix("Host: "))
                .unwrap_or("")
                .to_owned();
            let body = format!("backend saw {target} host={host}");
            let _ = write!(
                c,
                "HTTP/1.1 200 OK\r\nX-Backend: yes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (port, h)
}

#[test]
fn backend_proxies_every_path_including_health() {
    let (bport, _h) = backend();
    let url = format!("http://127.0.0.1:{bport}");
    let (_s, port) = start(&["--backend", &url]);
    let resp = get(port, "/some/path?x=1");
    assert!(resp.contains("X-Backend: yes"), "{resp}");
    let (_, body) = status_and_body(&resp);
    assert_eq!(
        body,
        format!("backend saw /some/path?x=1 host=127.0.0.1:{bport}")
    );
    let resp = get(port, "/health");
    let (_, body) = status_and_body(&resp);
    assert!(body.starts_with("backend saw /health"), "{body}");
}

#[test]
fn proxy_is_an_alias_for_backend() {
    let (bport, _h) = backend();
    let url = format!("http://127.0.0.1:{bport}");
    let (_s, port) = start(&["--proxy", &url]);
    assert!(get(port, "/x").contains("backend saw /x"));
}

#[test]
fn backend_without_host_is_fatal() {
    let o = Command::new(env!("CARGO_BIN_EXE_chisel"))
        .args([
            "server",
            "--port",
            &free_port().to_string(),
            "--backend",
            "nohost",
        ])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("server: Missing protocol (nohost)"), "{err}");
}

#[test]
fn backend_logs_reverse_proxy_enabled() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_chisel"))
        .args([
            "server",
            "--host",
            "127.0.0.1",
            "--port",
            &free_port().to_string(),
        ])
        .args(["--backend", "http://127.0.0.1:1"])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(800));
    let _ = child.kill();
    let o = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("server: Reverse proxy enabled"), "{err}");
}

/// A chisel-subprotocol upgrade request with `omit` header removed and `set` replaced.
fn chisel_upgrade(headers: &[(&str, &str)]) -> String {
    let mut req = String::from("GET / HTTP/1.1\r\nHost: x\r\n");
    for (n, v) in headers {
        req.push_str(&format!("{n}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req
}

const GOOD: [(&str, &str); 5] = [
    ("Connection", "Upgrade"),
    ("Upgrade", "websocket"),
    ("Sec-WebSocket-Version", "13"),
    ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ=="),
    ("Sec-WebSocket-Protocol", "chisel-v3"),
];

/// gorilla/websocket server.go:128-160: a bad handshake is answered 400 before the upgrade.
#[test]
fn malformed_chisel_upgrades_get_400_like_gorilla() {
    let (_s, port) = start(&[]);
    let without = |name: &str| -> Vec<(&str, &str)> {
        GOOD.iter().copied().filter(|(n, _)| *n != name).collect()
    };
    let mut bad_version = without("Sec-WebSocket-Version");
    bad_version.push(("Sec-WebSocket-Version", "12"));
    let mut bad_key = without("Sec-WebSocket-Key");
    bad_key.push(("Sec-WebSocket-Key", "short"));
    for (what, headers) in [
        ("no Connection", without("Connection")),
        ("no Sec-WebSocket-Version", without("Sec-WebSocket-Version")),
        ("version 12", bad_version),
        ("no key", without("Sec-WebSocket-Key")),
        ("bad key", bad_key),
    ] {
        let resp = raw(port, &chisel_upgrade(&headers));
        assert!(resp.starts_with("HTTP/1.1 400"), "{what}: {resp}");
    }
    // A valid upgrade stays open, so read just the start of the answer.
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.write_all(chisel_upgrade(&GOOD).as_bytes()).unwrap();
    let mut first = [0u8; 12];
    s.read_exact(&mut first).unwrap();
    assert_eq!(&first, b"HTTP/1.1 101");
}

/// A one-shot HTTPS backend using the committed self-signed fixture (CA:FALSE, SAN 127.0.0.1).
/// It answers with the SNI name it was asked for, then closes.
fn tls_backend() -> (u16, std::thread::JoinHandle<()>) {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
    let certs: Vec<_> = CertificateDer::pem_file_iter(format!("{dir}/backend.pem"))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let key = PrivateKeyDer::from_pem_file(format!("{dir}/backend.key")).unwrap();
    let config = std::sync::Arc::new(
        rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .unwrap(),
    );
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let h = std::thread::spawn(move || {
        let (tcp, _) = l.accept().unwrap();
        let conn = rustls::ServerConnection::new(config).unwrap();
        let mut tls = rustls::StreamOwned::new(conn, tcp);
        let mut buf = [0u8; 4096];
        let n = tls.read(&mut buf).unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]).into_owned();
        let target = req.split_whitespace().nth(1).unwrap_or("").to_owned();
        let body = format!("tls backend saw {target}");
        let _ = write!(
            tls,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        tls.conn.send_close_notify();
        let _ = tls.flush();
    });
    (port, h)
}

/// Go's `ReverseProxy` speaks TLS to an `https://` backend, verifying against the system
/// roots (which `SSL_CERT_FILE` overrides, as in Go).
#[test]
fn https_backend_is_proxied_over_tls() {
    let (bport, _h) = tls_backend();
    let url = format!("https://127.0.0.1:{bport}");
    let ca = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/backend.pem");
    let (_s, port) = start_with_env(&["--backend", &url], &[("SSL_CERT_FILE", ca)]);
    let resp = get(port, "/secure");
    let (status, body) = status_and_body(&resp);
    assert!(status.contains("200"), "{resp}");
    assert_eq!(body, "tls backend saw /secure");
}

/// An untrusted backend certificate is a failed proxy, never a cleartext or unverified one.
#[test]
fn https_backend_with_untrusted_certificate_is_not_proxied() {
    let (bport, _h) = tls_backend();
    let url = format!("https://127.0.0.1:{bport}");
    let (_s, port) = start(&["--backend", &url]);
    let resp = get(port, "/secure");
    assert!(!resp.contains("tls backend saw"), "{resp}");
}
