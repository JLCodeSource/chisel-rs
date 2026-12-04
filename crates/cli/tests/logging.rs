//! Per-handle logging (decision 0004, addendum A): each handle's lines go to its own sink,
//! with its own `verbose`, and nothing of one handle reaches another's sink.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chisel_rs::log::{Level, LogSink, Record};
use chisel_rs::{client, server};
use tokio::time::timeout;

/// A sink that keeps `<level> <line>` for every record it receives.
fn capture() -> (LogSink, Arc<Mutex<Vec<String>>>) {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let kept = lines.clone();
    let sink = LogSink::new(move |record: &Record<'_>| {
        let level = match record.level {
            Level::Info => "info",
            Level::Debug => "debug",
            Level::Request => "request",
            _ => "other",
        };
        kept.lock()
            .unwrap()
            .push(format!("{level} {}", record.line()));
    });
    (sink, lines)
}

fn has(lines: &Arc<Mutex<Vec<String>>>, needle: &str) -> bool {
    lines.lock().unwrap().iter().any(|l| l.contains(needle))
}

/// Sends `request` raw to `addr` and returns what the server answers before it closes the
/// connection, which it must do within 10 s. A reset ends the answer early, without failing.
async fn raw_exchange(addr: std::net::SocketAddr, request: &[u8]) -> Vec<u8> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut conn = tokio::net::TcpStream::connect(addr).await.unwrap();
    conn.write_all(request).await.unwrap();
    let mut answer = Vec::new();
    let read = conn.read_to_end(&mut answer);
    let _ = timeout(Duration::from_secs(10), read)
        .await
        .expect("the server did not close the connection");
    answer
}

async fn server(seed: &str, verbose: bool, sink: LogSink) -> server::Server {
    let mut config = server::Config::default();
    config.key_seed = seed.into();
    config.verbose = verbose;
    config.log = Some(sink);
    let server = server::Server::new(config).unwrap();
    server.start("127.0.0.1", "0").await.unwrap();
    server
}

#[tokio::test]
async fn each_handle_logs_to_its_own_sink_at_its_own_verbosity() {
    let (sink_a, a) = capture();
    let (sink_b, b) = capture();
    let (sink_c, c) = capture();
    let quiet = server("logging-a", false, sink_a).await;
    let loud = server("logging-b", true, sink_b).await;

    // A verbose client of the verbose server: a full session, handshake to close.
    let local = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut config = client::Config::default();
    config.server = format!("http://{}", loud.local_addr().unwrap());
    config.fingerprint = loud.fingerprint().to_owned();
    config.remotes = vec![format!("127.0.0.1:{local}:127.0.0.1:1")];
    config.verbose = true;
    config.log = Some(sink_c);
    let client = client::Client::new(config).unwrap();
    client.start().await.unwrap();
    assert!(
        timeout(Duration::from_secs(10), client.ready())
            .await
            .unwrap()
    );
    client.close();
    client.wait().await.unwrap();
    quiet.shutdown();
    loud.shutdown();
    quiet.wait().await.unwrap();
    loud.wait().await.unwrap();

    // Each server's own fingerprint line, in Go's text, and only there.
    let fp_a = format!("info server: Fingerprint {}", quiet.fingerprint());
    let fp_b = format!("info server: Fingerprint {}", loud.fingerprint());
    assert!(has(&a, &fp_a) && !has(&a, &fp_b), "{:?}", a.lock().unwrap());
    assert!(has(&b, &fp_b) && !has(&b, &fp_a), "{:?}", b.lock().unwrap());

    // The SSH session's lines (logged from russh's own task) reach the verbose server's
    // sink, debug ones included; the quiet server saw no session and logs no debug.
    assert!(
        has(&b, "debug server: session#1: Handshaking"),
        "{:?}",
        b.lock().unwrap()
    );
    assert!(
        has(&b, "info server: session#1: Open"),
        "{:?}",
        b.lock().unwrap()
    );
    assert!(!has(&a, "session#"), "{:?}", a.lock().unwrap());
    assert!(!a.lock().unwrap().iter().any(|l| l.starts_with("debug ")));

    // The client's lines go to the client's sink, debug included, and to no server's.
    assert!(has(&c, "info client: Connected"), "{:?}", c.lock().unwrap());
    assert!(
        has(&c, "debug client: Sending config"),
        "{:?}",
        c.lock().unwrap()
    );
    assert!(has(&c, "info client: Cancelled"), "{:?}", c.lock().unwrap());
    assert!(!has(&a, "client: ") && !has(&b, "client: "));
    assert!(!has(&c, "server: "));
}

#[test]
fn lines_logged_inside_new_reach_the_sink_too() {
    let path = std::env::temp_dir().join(format!("chisel-logging-{}.json", std::process::id()));
    std::fs::write(&path, r#"{"me:pw": [""]}"#).unwrap();
    let (sink, lines) = capture();
    let mut config = server::Config::default();
    config.key_seed = "logging-new".into();
    config.auth_file = path.to_string_lossy().into_owned();
    config.log = Some(sink);
    let built = server::Server::new(config);
    let _ = std::fs::remove_file(&path);
    built.unwrap();
    let expected = format!(
        "info server: users: Loading configuration file {}",
        path.display()
    );
    assert_eq!(*lines.lock().unwrap(), vec![expected]);
}

/// Go's `-v` request log (jpillora/requestlog, `server/server.go:175-179`) goes through the
/// handle's logger too: a verbose server's sink gets one `Request` record per answered HTTP
/// request, in requestlog's format with no `server: ` prefix, and a quiet server's gets none.
#[tokio::test]
async fn request_log_lines_reach_the_sink_of_a_verbose_server_only() {
    for verbose in [true, false] {
        let (sink, lines) = capture();
        let server = server(&format!("logging-requests-{verbose}"), verbose, sink).await;
        let request = b"GET /no-such-page HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n";
        let answer = raw_exchange(server.local_addr().unwrap(), request).await;
        assert!(
            answer.starts_with(b"HTTP/1.1 404"),
            "{}",
            String::from_utf8_lossy(&answer)
        );
        server.shutdown();
        server.wait().await.unwrap();
        let requests: Vec<String> = lines
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.starts_with("request "))
            .cloned()
            .collect();
        if verbose {
            assert_eq!(requests.len(), 1, "{:?}", lines.lock().unwrap());
            assert!(
                requests[0].contains(" GET /no-such-page 404 "),
                "{requests:?}"
            );
            assert!(!requests[0].contains("server: "), "{requests:?}");
        } else {
            assert!(requests.is_empty(), "{requests:?}");
        }
    }
}

/// Go's reverse proxy logs a failed backend on the standard logger (`http: proxy error: …`,
/// no `server: ` prefix, with or without `-v`). That line belongs to the handle too: its
/// sink gets it as an Info record whose line has no prefix.
#[tokio::test]
async fn proxy_errors_reach_the_sink_without_a_prefix() {
    // Bound but never listening: a connect is refused, and the port stays ours.
    let closed = tokio::net::TcpSocket::new_v4().unwrap();
    closed.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let closed_addr = closed.local_addr().unwrap();
    let backend = format!("http://{closed_addr}");
    // The backend must stay closed for the whole test: if another process could listen on
    // its port, the answer would not be a 502 (crs-izc).
    assert!(
        std::net::TcpListener::bind(closed_addr).is_err(),
        "the closed backend's port {closed_addr} can be taken by another listener"
    );
    // The proxy's dial must fail at once on every OS, or the 502 never comes (crs-izc on
    // macOS, where a SYN to a bound socket that is not listening is dropped, not refused).
    let dial = timeout(
        Duration::from_secs(2),
        tokio::net::TcpStream::connect(closed_addr),
    )
    .await;
    assert!(
        matches!(dial, Ok(Err(_))),
        "a dial to the closed backend {closed_addr} did not fail within 2s: {dial:?}"
    );
    let (sink, lines) = capture();
    let mut config = server::Config::default();
    config.key_seed = "logging-proxy-error".into();
    config.backend = backend;
    config.log = Some(sink);
    let server = server::Server::new(config).unwrap();
    server.start("127.0.0.1", "0").await.unwrap();
    let request = b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n";
    let answer = raw_exchange(server.local_addr().unwrap(), request).await;
    assert!(
        answer.starts_with(b"HTTP/1.1 502"),
        "{}",
        String::from_utf8_lossy(&answer)
    );
    server.shutdown();
    server.wait().await.unwrap();
    let lines = lines.lock().unwrap();
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("info http: proxy error: ")),
        "{lines:?}"
    );
}

/// Go's net/http logs a failed TLS handshake on the standard logger
/// (`http: TLS handshake error from <addr>: <err>`); with `--tls-domain` that line belongs to
/// the handle too. A client that sends no TLS at all fails the handshake at once, before any
/// certificate is needed.
#[tokio::test]
async fn tls_handshake_errors_reach_the_sink_without_a_prefix() {
    let (sink, lines) = capture();
    let mut config = server::Config::default();
    config.key_seed = "logging-tls-handshake".into();
    config.tls.domains = vec!["example.com".into()];
    config.log = Some(sink);
    // No ACME cache at all (`-` disables it), so nothing is written under the user's home.
    unsafe { std::env::set_var("CHISEL_LE_CACHE", "-") };
    let server = server::Server::new(config).unwrap();
    server.start("127.0.0.1", "0").await.unwrap();
    raw_exchange(
        server.local_addr().unwrap(),
        b"GET / HTTP/1.1\r\nHost: example.com\r\n\r\n",
    )
    .await;
    server.shutdown();
    server.wait().await.unwrap();
    let lines = lines.lock().unwrap();
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("info http: TLS handshake error from 127.0.0.1:")),
        "{lines:?}"
    );
}
