//! In-process tests for the chisel WebSocket plumbing (crs-36a): the client upgrade
//! (`ws_upgrade`, `ws_upgrade_tls`), the server side (`ws_accept`) and the `WsStream`
//! byte-stream adapter, over tokio duplex pipes or loopback TLS. No Go binary.

use std::sync::Arc;
use std::time::Duration;

use chisel_tunnel::{MAX_HEAD, PROTOCOL_VERSION, Prefixed, WsStream, ws_accept, ws_upgrade};
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::Role;

const TIMEOUT: Duration = Duration::from_secs(5);

/// The client end `ws_upgrade` returns over a duplex pipe.
type ClientWs = WsStream<WebSocketStream<Prefixed<DuplexStream>>>;

/// A parsed upgrade request: its request line and headers in order.
struct Request {
    line: String,
    headers: Vec<(String, String)>,
}

impl Request {
    async fn read<S: AsyncRead + Unpin>(stream: &mut S) -> Request {
        // A peer sends nothing past its head before the other side answers, so the
        // borrowed Prefixed has nothing to replay and the stream can be used as is.
        let mut stream = Prefixed::new(stream);
        let head = stream.read_head(MAX_HEAD).await.unwrap();
        assert!(stream.buffer().is_empty(), "bytes past the head were read");
        let head = String::from_utf8(head).unwrap();
        let mut lines = head.split("\r\n").filter(|l| !l.is_empty());
        let line = lines.next().unwrap().to_string();
        let headers = lines
            .map(|l| {
                let (n, v) = l.split_once(':').unwrap();
                (n.to_string(), v.trim().to_string())
            })
            .collect();
        Request { line, headers }
    }

    fn all(&self, name: &str) -> Vec<&str> {
        self.headers
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .collect()
    }

    fn get(&self, name: &str) -> &str {
        match self.all(name).as_slice() {
            [v] => v,
            other => panic!("{name}: {other:?}"),
        }
    }
}

/// Go's server answer: `101` with the accept key, and no `Sec-WebSocket-Protocol` echo
/// (docs/protocol.md, Gotchas #4).
fn go_101(req: &Request) -> String {
    let accept = derive_accept_key(req.get("Sec-WebSocket-Key").as_bytes());
    format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\n\r\n"
    )
}

/// Runs `ws_upgrade` against a peer that reads the request and answers with
/// `respond(request)`. Returns the upgrade result, the request and the peer's stream.
async fn upgrade_against(
    headers: &[(&str, &str)],
    respond: impl FnOnce(&Request) -> String + Send + 'static,
) -> (std::io::Result<ClientWs>, Request, DuplexStream) {
    let (client, mut server) = tokio::io::duplex(1 << 20);
    let peer = tokio::spawn(async move {
        let req = Request::read(&mut server).await;
        server.write_all(respond(&req).as_bytes()).await.unwrap();
        (req, server)
    });
    let headers: Vec<(String, String)> = headers
        .iter()
        .map(|(n, v)| (n.to_string(), v.to_string()))
        .collect();
    let ws = tokio::time::timeout(
        TIMEOUT,
        ws_upgrade(client, "example.com:8080", "/", &headers, 0),
    )
    .await
    .expect("ws_upgrade hung");
    let (req, server) = peer.await.unwrap();
    (ws, req, server)
}

/// A connected pair: the chisel client (`ws_upgrade`) and a raw tungstenite server on the
/// other end, to see exactly which messages the client sends and to send it any message.
async fn client_and_raw_server() -> (ClientWs, WebSocketStream<DuplexStream>) {
    let (ws, _req, server) = upgrade_against(&[], go_101).await;
    let raw = WebSocketStream::from_raw_socket(server, Role::Server, None).await;
    (ws.unwrap(), raw)
}

/// A connected pair of chisel ends: `ws_upgrade` against `ws_accept`.
async fn client_and_server() -> (ClientWs, WsStream<WebSocketStream<DuplexStream>>) {
    let (client, mut server) = tokio::io::duplex(1 << 20);
    let accept = tokio::spawn(async move {
        let req = Request::read(&mut server).await;
        ws_accept(server, req.get("Sec-WebSocket-Key"), 0)
            .await
            .unwrap()
    });
    let client = ws_upgrade(client, "h:1", "/", &[], 0).await.unwrap();
    (client, accept.await.unwrap())
}

async fn read_n<S: AsyncRead + Unpin>(s: &mut S, n: usize) -> Vec<u8> {
    let mut buf = vec![0; n];
    tokio::time::timeout(TIMEOUT, s.read_exact(&mut buf))
        .await
        .expect("read hung")
        .unwrap();
    buf
}

async fn next_message(raw: &mut WebSocketStream<DuplexStream>) -> Message {
    tokio::time::timeout(TIMEOUT, raw.next())
        .await
        .expect("no message")
        .expect("stream ended")
        .unwrap()
}

fn binary_sizes(messages: &[Message]) -> Vec<usize> {
    messages
        .iter()
        .map(|m| match m {
            Message::Binary(b) => b.len(),
            other => panic!("non-binary message {other:?}"),
        })
        .collect()
}

// ---- The client upgrade ----

/// The request Go's dialer sends (`client/client_connect.go:89-103`, gorilla `websocket.Dialer`): GET of the path, Host,
/// the websocket upgrade headers and `Sec-WebSocket-Protocol: chisel-v3`.
#[tokio::test]
async fn upgrade_request_carries_the_websocket_headers_and_subprotocol() {
    let (ws, req, _) = upgrade_against(&[], go_101).await;
    ws.unwrap();
    assert_eq!(req.line, "GET / HTTP/1.1");
    assert_eq!(req.get("Host"), "example.com:8080");
    assert_eq!(req.get("Upgrade"), "websocket");
    assert_eq!(req.get("Connection"), "Upgrade");
    assert_eq!(req.get("Sec-WebSocket-Version"), "13");
    assert_eq!(req.get("Sec-WebSocket-Protocol"), PROTOCOL_VERSION);
    assert_eq!(PROTOCOL_VERSION, "chisel-v3");
    // A random 16-byte nonce, base64: 24 characters.
    assert_eq!(req.get("Sec-WebSocket-Key").len(), 24);
}

/// Each upgrade uses a fresh key.
#[tokio::test]
async fn every_upgrade_uses_a_new_key() {
    let (_, a, _) = upgrade_against(&[], go_101).await;
    let (_, b, _) = upgrade_against(&[], go_101).await;
    assert_ne!(a.get("Sec-WebSocket-Key"), b.get("Sec-WebSocket-Key"));
}

/// `--header` values pass through in order, and a `Host` header (`--hostname`) replaces the
/// default rather than adding a second one.
#[tokio::test]
async fn extra_headers_pass_through_and_host_replaces_the_default() {
    let (ws, req, _) = upgrade_against(
        &[("X-One", "1"), ("host", "front.example"), ("X-Two", "a: b")],
        go_101,
    )
    .await;
    ws.unwrap();
    assert_eq!(req.get("Host"), "front.example");
    assert_eq!(req.get("X-One"), "1");
    assert_eq!(req.get("X-Two"), "a: b");
    let names: Vec<&str> = req.headers.iter().map(|(n, _)| n.as_str()).collect();
    let one = names.iter().position(|n| *n == "X-One").unwrap();
    let two = names.iter().position(|n| *n == "X-Two").unwrap();
    assert!(one < two, "{names:?}");
}

/// Go's server accepts the subprotocol but never echoes it; the upgrade must still succeed
/// (tungstenite's own client would reject it, docs/protocol.md Gotchas #4).
#[tokio::test]
async fn upgrade_succeeds_without_the_subprotocol_echoed() {
    let (ws, _, _) = upgrade_against(&[], go_101).await;
    assert!(ws.is_ok(), "{:?}", ws.err());
}

/// An echoed subprotocol (as `ws_accept` sends) is fine too.
#[tokio::test]
async fn upgrade_succeeds_with_the_subprotocol_echoed() {
    let (ws, _, _) = upgrade_against(&[], |req| {
        go_101(req).replace(
            "\r\n\r\n",
            &format!("\r\nSec-WebSocket-Protocol: {PROTOCOL_VERSION}\r\n\r\n"),
        )
    })
    .await;
    assert!(ws.is_ok(), "{:?}", ws.err());
}

/// Header names in the answer are case-insensitive and values may carry spaces.
#[tokio::test]
async fn accept_header_is_matched_case_insensitively() {
    let (ws, _, _) = upgrade_against(&[], |req| {
        go_101(req).replace("Sec-WebSocket-Accept: ", "sec-websocket-accept:   ")
    })
    .await;
    assert!(ws.is_ok(), "{:?}", ws.err());
}

/// Anything but `101` fails with the status line, e.g. a server without websocket support.
#[tokio::test]
async fn non_101_answer_fails_with_the_status_line() {
    let (ws, _, _) = upgrade_against(&[], |_| {
        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_string()
    })
    .await;
    let err = ws.err().expect("upgrade succeeded");
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    assert!(err.to_string().contains("HTTP/1.1 404 Not Found"), "{err}");
}

/// A `101` whose accept key is not derived from our nonce fails.
#[tokio::test]
async fn wrong_accept_key_fails() {
    let (ws, _, _) = upgrade_against(&[], |_| {
        let accept = derive_accept_key(b"not the key we sent");
        format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Accept: {accept}\r\n\r\n"
        )
    })
    .await;
    let err = ws.err().expect("upgrade succeeded");
    assert!(err.to_string().contains("Sec-WebSocket-Accept"), "{err}");
}

/// A `101` without any accept key fails.
#[tokio::test]
async fn missing_accept_key_fails() {
    let (ws, _, _) = upgrade_against(&[], |_| {
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n"
            .to_string()
    })
    .await;
    let err = ws.err().expect("upgrade succeeded");
    assert!(err.to_string().contains("Sec-WebSocket-Accept"), "{err}");
}

/// A peer that closes before answering fails the upgrade instead of hanging. (A peer that
/// stays silent is the caller's to bound: the client wraps the upgrade in
/// `CHISEL_WS_TIMEOUT`, Go's `HandshakeTimeout`.)
#[tokio::test]
async fn peer_closing_before_answering_fails() {
    let (client, mut server) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move {
        Request::read(&mut server).await;
        // Dropped here without an answer.
    });
    let r = tokio::time::timeout(TIMEOUT, ws_upgrade(client, "h:1", "/", &[], 0))
        .await
        .expect("ws_upgrade hung");
    let err = r.err().expect("upgrade succeeded");
    assert_eq!(err.kind(), std::io::ErrorKind::UnexpectedEof);
}

/// An answer head over `MAX_HEAD` is refused rather than buffered without bound.
#[tokio::test]
async fn oversized_answer_head_fails() {
    let (ws, _, _) = upgrade_against(&[], |_| {
        format!(
            "HTTP/1.1 101 Switching Protocols\r\nX-Pad: {}\r\n\r\n",
            "a".repeat(MAX_HEAD)
        )
    })
    .await;
    let err = ws.err().expect("upgrade succeeded");
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    assert!(err.to_string().contains("too large"), "{err}");
}

/// Websocket frames that follow the `101` in the same write are not lost: the head is read
/// byte-wise and the rest is left for the websocket.
#[tokio::test]
async fn frames_right_after_the_answer_head_are_kept() {
    let (client, mut server) = tokio::io::duplex(1 << 20);
    let peer = tokio::spawn(async move {
        let req = Request::read(&mut server).await;
        let mut raw = WebSocketStream::from_raw_socket(server, Role::Server, None).await;
        // Hand the 101 and the first frame to the socket in one go.
        let head = go_101(&req);
        raw.get_mut().write_all(head.as_bytes()).await.unwrap();
        raw.send(Message::Binary(b"hello"[..].into()))
            .await
            .unwrap();
        raw
    });
    let mut ws = ws_upgrade(client, "h:1", "/", &[], 0).await.unwrap();
    let _raw = peer.await.unwrap();
    assert_eq!(read_n(&mut ws, 5).await, b"hello");
}

// ---- The server side ----

/// `ws_accept` answers `101` with the accept key for the client's nonce and echoes the
/// subprotocol (`server_handler.go:19-31`).
#[tokio::test]
async fn accept_answers_101_with_the_key_and_subprotocol() {
    let (mut client, server) = tokio::io::duplex(1 << 20);
    let key = "dGhlIHNhbXBsZSBub25jZQ==";
    let accept = tokio::spawn(async move { ws_accept(server, &format!(" {key} "), 0).await });
    let answer = Request::read(&mut client).await;
    accept.await.unwrap().unwrap();
    assert_eq!(answer.line, "HTTP/1.1 101 Switching Protocols");
    // RFC 6455's worked example.
    assert_eq!(
        answer.get("Sec-WebSocket-Accept"),
        "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
    );
    assert_eq!(answer.get("Sec-WebSocket-Protocol"), PROTOCOL_VERSION);
    assert_eq!(answer.get("Upgrade"), "websocket");
}

// ---- WsStream ----

/// Bytes flow both ways between the two chisel ends.
#[tokio::test]
async fn data_flows_both_ways() {
    let (mut client, mut server) = client_and_server().await;
    client.write_all(b"ping from client").await.unwrap();
    client.flush().await.unwrap();
    assert_eq!(read_n(&mut server, 16).await, b"ping from client");
    server.write_all(b"pong from server").await.unwrap();
    server.flush().await.unwrap();
    assert_eq!(read_n(&mut client, 16).await, b"pong from server");
}

/// Reads ignore message boundaries: one read can span messages, and a message can be read
/// in pieces smaller than itself.
#[tokio::test]
async fn reads_cross_message_boundaries() {
    let (mut ws, mut raw) = client_and_raw_server().await;
    for chunk in [&b"abc"[..], b"defgh", b"", b"ij"] {
        raw.send(Message::Binary(chunk.to_vec().into()))
            .await
            .unwrap();
    }
    // Two bytes at a time across the boundaries, then the rest.
    assert_eq!(read_n(&mut ws, 2).await, b"ab");
    assert_eq!(read_n(&mut ws, 2).await, b"cd");
    assert_eq!(read_n(&mut ws, 6).await, b"efghij");
}

/// A single read returns at most what is left of the current message (like Go's
/// `wsConn.Read`), and never blocks for more once it has something.
#[tokio::test]
async fn a_read_returns_what_the_current_message_holds() {
    let (mut ws, mut raw) = client_and_raw_server().await;
    raw.send(Message::Binary(b"abc"[..].into())).await.unwrap();
    raw.send(Message::Binary(b"defgh"[..].into()))
        .await
        .unwrap();
    let mut buf = [0u8; 64];
    let n = tokio::time::timeout(TIMEOUT, ws.read(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&buf[..n], b"abc");
    let n = tokio::time::timeout(TIMEOUT, ws.read(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&buf[..n], b"defgh");
}

/// Text messages are not part of the byte stream and are skipped.
#[tokio::test]
async fn text_messages_are_skipped() {
    let (mut ws, mut raw) = client_and_raw_server().await;
    raw.send(Message::Text("ignored".into())).await.unwrap();
    raw.send(Message::Binary(b"kept"[..].into())).await.unwrap();
    assert_eq!(read_n(&mut ws, 4).await, b"kept");
}

/// An SSH packet goes out as its first 4096 bytes, then the rest (PR 93, Go's
/// `bufio.Writer`), and arrives that way at the peer.
#[tokio::test]
async fn a_packet_reaches_the_peer_as_4096_bytes_then_the_rest() {
    let (mut ws, mut raw) = client_and_raw_server().await;
    let packet: Vec<u8> = (0..32 * 1024 + 64).map(|i| (i % 251) as u8).collect();
    ws.write_all(&packet).await.unwrap();
    ws.flush().await.unwrap();
    let a = next_message(&mut raw).await;
    let b = next_message(&mut raw).await;
    assert_eq!(
        binary_sizes(&[a.clone(), b.clone()]),
        [4096, packet.len() - 4096]
    );
    let mut got = a.into_data().to_vec();
    got.extend_from_slice(&b.into_data());
    assert_eq!(got, packet);
}

/// No message exceeds 64 KiB, far under Go's 512 KiB read limit (`conn_ws.go:20-21`), and
/// a large write arrives whole and in order.
#[tokio::test]
async fn large_writes_arrive_whole_in_messages_of_at_most_64_kib() {
    let (mut ws, mut raw) = client_and_raw_server().await;
    let data: Vec<u8> = (0..600 * 1024).map(|i| (i % 253) as u8).collect();
    let writer = tokio::spawn(async move {
        ws.write_all(&data).await.unwrap();
        ws.flush().await.unwrap();
        (ws, data)
    });
    let mut got = Vec::new();
    let mut sizes = Vec::new();
    while got.len() < 600 * 1024 {
        let m = next_message(&mut raw).await;
        sizes.extend(binary_sizes(std::slice::from_ref(&m)));
        got.extend_from_slice(&m.into_data());
    }
    let (_ws, data) = writer.await.unwrap();
    assert_eq!(got, data);
    assert!(sizes.iter().all(|&s| s <= 64 * 1024), "{sizes:?}");
    assert_eq!(sizes[..2], [4096, 64 * 1024]);
}

/// A close frame from the peer is end of stream: reads return 0.
#[tokio::test]
async fn a_close_frame_is_end_of_stream() {
    let (mut ws, mut raw) = client_and_raw_server().await;
    raw.send(Message::Binary(b"last"[..].into())).await.unwrap();
    raw.close(None).await.unwrap();
    assert_eq!(read_n(&mut ws, 4).await, b"last");
    let mut buf = [0u8; 8];
    let n = tokio::time::timeout(TIMEOUT, ws.read(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(n, 0);
}

/// Shutting the stream down sends a close frame to the peer.
#[tokio::test]
async fn shutdown_sends_a_close_frame() {
    let (mut ws, mut raw) = client_and_raw_server().await;
    ws.shutdown().await.unwrap();
    assert!(matches!(next_message(&mut raw).await, Message::Close(_)));
}

/// A peer that vanishes without a close frame ends the stream with an error or EOF, never
/// a hang.
#[tokio::test]
async fn a_vanished_peer_ends_reads() {
    let (mut ws, raw) = client_and_raw_server().await;
    drop(raw);
    let mut buf = [0u8; 8];
    let r = tokio::time::timeout(TIMEOUT, ws.read(&mut buf))
        .await
        .expect("read hung");
    assert!(matches!(r, Ok(0) | Err(_)), "{r:?}");
}

/// Pings are answered with a pong carrying the same payload, and are not part of the
/// byte stream.
#[tokio::test]
async fn pings_are_answered_and_skipped() {
    let (mut ws, mut raw) = client_and_raw_server().await;
    raw.send(Message::Ping(b"are you there"[..].into()))
        .await
        .unwrap();
    raw.send(Message::Binary(b"data"[..].into())).await.unwrap();
    assert_eq!(read_n(&mut ws, 4).await, b"data");
    ws.flush().await.unwrap();
    assert_eq!(
        next_message(&mut raw).await,
        Message::Pong(b"are you there"[..].into())
    );
}

/// Pongs from the peer (answers to our own pings) are skipped too.
#[tokio::test]
async fn pongs_are_skipped() {
    let (mut ws, mut raw) = client_and_raw_server().await;
    raw.send(Message::Pong(b"x"[..].into())).await.unwrap();
    raw.send(Message::Binary(b"data"[..].into())).await.unwrap();
    assert_eq!(read_n(&mut ws, 4).await, b"data");
}

// ---- TLS ----

/// A TLS acceptor on a loopback listener with a self-signed certificate for `cert_name`,
/// and a client config that trusts exactly that certificate.
async fn tls_listener(
    cert_name: &str,
) -> (
    tokio::net::TcpListener,
    tokio_rustls::TlsAcceptor,
    Arc<tokio_rustls::rustls::ClientConfig>,
) {
    use tokio_rustls::rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    use tokio_rustls::rustls::{ClientConfig, RootCertStore, ServerConfig};

    let cert = rcgen::generate_simple_self_signed(vec![cert_name.to_string()]).unwrap();
    let cert_der = cert.cert.der().clone();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der()));
    let server_config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![cert_der.clone()], key)
        .unwrap();
    let mut roots = RootCertStore::empty();
    roots.add(cert_der).unwrap();
    let client_config = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    (
        listener,
        tokio_rustls::TlsAcceptor::from(Arc::new(server_config)),
        Arc::new(client_config),
    )
}

/// `ws_upgrade_tls` to `addr`, verifying the name `localhost`.
async fn upgrade_tls_to(
    addr: std::net::SocketAddr,
    config: Arc<tokio_rustls::rustls::ClientConfig>,
) -> std::io::Result<WsStream<WebSocketStream<Prefixed<TlsStream<tokio::net::TcpStream>>>>> {
    let tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
    chisel_tunnel::ws_upgrade_tls(
        tcp,
        &format!("localhost:{}", addr.port()),
        ServerName::try_from("localhost").unwrap(),
        config,
        "/",
        &[],
        0,
    )
    .await
}

/// `ws_upgrade_tls` upgrades over a verified TLS connection, and bytes flow through it.
#[tokio::test]
async fn upgrade_over_tls() {
    let (listener, acceptor, client_config) = tls_listener("localhost").await;
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut tls = acceptor.accept(tcp).await.unwrap();
        let req = Request::read(&mut tls).await;
        let mut ws = ws_accept(tls, req.get("Sec-WebSocket-Key"), 0)
            .await
            .unwrap();
        let got = read_n(&mut ws, 5).await;
        ws.write_all(&got).await.unwrap();
        ws.flush().await.unwrap();
        (req, ws)
    });

    let mut ws = upgrade_tls_to(addr, client_config).await.unwrap();
    ws.write_all(b"hello").await.unwrap();
    ws.flush().await.unwrap();
    assert_eq!(read_n(&mut ws, 5).await, b"hello");
    let (req, _server_ws) = server.await.unwrap();
    assert_eq!(req.get("Host"), format!("localhost:{}", addr.port()));
    assert_eq!(req.get("Sec-WebSocket-Protocol"), PROTOCOL_VERSION);
}

/// A certificate for another name fails the TLS handshake.
#[tokio::test]
async fn upgrade_over_tls_rejects_a_certificate_for_another_name() {
    let (listener, acceptor, client_config) = tls_listener("other.example").await;
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let _ = acceptor.accept(tcp).await;
    });
    let r = upgrade_tls_to(addr, client_config).await;
    assert!(r.is_err(), "upgrade succeeded against the wrong name");
}
