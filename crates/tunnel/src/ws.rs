use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use futures_util::{Sink, Stream};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::ClientConfig;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::client::generate_key;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

/// The WebSocket subprotocol and SSH banner infix (`share/version.go:12`).
pub const PROTOCOL_VERSION: &str = "chisel-v3";

type WsError = tokio_tungstenite::tungstenite::Error;

/// Largest binary message written. russh writes one framed SSH packet per write and the cap
/// leaves room for it, so each packet is one message. The tunnel's copy chunk is sized so that
/// packet stays under 32768 bytes (`stats::COPY_BUF_SIZE`): Go's `ReadMessage` buffers a
/// message with `io.ReadAll`, and anything over 32 KiB becomes a large (40 KiB) allocation.
/// Go's `wsConn.Read` also re-copies the remainder of a message on every short read
/// (`share/cnet/conn_ws.go:61-69`), so messages holding many packets are costly for the Go peer.
/// Well below Go's read limit (`conn_ws.go:20-21`).
const MAX_MESSAGE: usize = 64 * 1024;

/// The first message of an SSH packet: Go's transport writes through a 4096-byte `bufio.Writer`,
/// which sends the first 4096 bytes of a packet as one message and the rest as another, and
/// reads the same way (a 4096-byte `bufio.Reader` fill, then the packet's remainder in one read).
/// Cut there, `wsConn.Read` never has a remainder to re-copy (`share/cnet/conn_ws.go:61-69`),
/// which was a fifth of the Go client's allocations against a Rust server.
const HEAD: usize = 4096;

/// Adapts a WebSocket of binary messages to a byte stream (Go's `cnet.wsConn`).
pub struct WsStream<S> {
    inner: S,
    buf: tokio_tungstenite::tungstenite::Bytes,
    pos: usize,
    /// The last write sent the head of a packet, so the next one is its rest.
    after_head: bool,
}

impl<S> WsStream<S> {
    pub fn new(inner: S) -> Self {
        Self {
            inner,
            buf: Default::default(),
            pos: 0,
            after_head: false,
        }
    }
}

fn io_err(e: WsError) -> io::Error {
    io::Error::other(e)
}

impl<S> AsyncRead for WsStream<S>
where
    S: Stream<Item = Result<Message, WsError>> + Unpin,
{
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        out: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            if self.pos < self.buf.len() {
                let n = out.remaining().min(self.buf.len() - self.pos);
                let p = self.pos;
                out.put_slice(&self.buf[p..p + n]);
                self.pos += n;
                return Poll::Ready(Ok(()));
            }
            match Pin::new(&mut self.inner).poll_next(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(None | Some(Ok(Message::Close(_)))) => return Poll::Ready(Ok(())),
                Poll::Ready(Some(Err(e))) => return Poll::Ready(Err(io_err(e))),
                Poll::Ready(Some(Ok(Message::Binary(b)))) => {
                    self.buf = b;
                    self.pos = 0;
                }
                Poll::Ready(Some(Ok(_))) => {}
            }
        }
    }
}

impl<S> AsyncWrite for WsStream<S>
where
    S: Sink<Message, Error = WsError> + Unpin,
{
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        match Pin::new(&mut self.inner).poll_ready(cx) {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(Err(e)) => return Poll::Ready(Err(io_err(e))),
            Poll::Ready(Ok(())) => {}
        }
        // A packet goes out as its first `HEAD` bytes, then the rest (see `HEAD`); anything
        // shorter is one message. Capped (see `MAX_MESSAGE`). The caller loops on the short count.
        let len = if !self.after_head && data.len() > HEAD {
            HEAD
        } else {
            data.len().min(MAX_MESSAGE)
        };
        self.after_head = len == HEAD && data.len() > HEAD;
        let data = &data[..len];
        Pin::new(&mut self.inner)
            .start_send(Message::Binary(data.to_vec().into()))
            .map_err(io_err)?;
        // No flush here: russh flushes after each batch of packets (`flush_into`) and after
        // the SSH id (CHISEL_PATCHES.md 12), so a batch shares one flush.
        Poll::Ready(Ok(data.len()))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx).map_err(io_err)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_close(cx).map_err(io_err)
    }
}

/// Longest HTTP head either side reads before giving up.
pub const MAX_HEAD: usize = 64 * 1024;

/// Reads an HTTP head up to and including the blank line. Byte-wise, so no body or
/// websocket frame bytes are consumed with it.
pub async fn read_head<S: AsyncRead + Unpin>(stream: &mut S, max: usize) -> io::Result<Vec<u8>> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() >= max {
            return Err(bad_data("HTTP head too large"));
        }
        head.push(stream.read_u8().await?);
    }
    Ok(head)
}

fn bad_data(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// The write buffer when `CHISEL_WS_BUFF_SIZE` is unset: a message of an SSH packet's size is
/// written at once, as Go's gorilla does, instead of waiting in tungstenite's 128 KiB default
/// to leave as 64-160 KB writes that the Go peer reads in bursts.
const DEFAULT_WRITE_BUFFER: usize = 4096;

/// The websocket config for `CHISEL_WS_BUFF_SIZE`: both buffer sizes, where 0 keeps the default.
fn buffer_config(buff_size: usize) -> WebSocketConfig {
    let config = WebSocketConfig::default();
    if buff_size == 0 {
        return config.write_buffer_size(DEFAULT_WRITE_BUFFER);
    }
    config
        .read_buffer_size(buff_size)
        .write_buffer_size(buff_size)
}

/// [`ws_upgrade`] after a TLS handshake (`wss://`) over `tcp`, using `config` and verifying
/// `server_name`.
pub async fn ws_upgrade_tls(
    tcp: TcpStream,
    host_port: &str,
    server_name: ServerName<'static>,
    config: Arc<ClientConfig>,
    path: &str,
    headers: &[(String, String)],
    buff_size: usize,
) -> io::Result<WsStream<WebSocketStream<TlsStream<TcpStream>>>> {
    let tls = TlsConnector::from(config).connect(server_name, tcp).await?;
    ws_upgrade(tls, host_port, path, headers, buff_size).await
}

/// Performs the chisel WebSocket upgrade over an already-connected `tcp` (plain, or tunnelled
/// through a proxy).
///
/// `host_port` is `host:port`, `path` the request path. `headers` are extra request
/// headers (`--header`). The upgrade is done by hand: Go's server accepts
/// `Sec-WebSocket-Protocol: chisel-v3` but never echoes it, which tungstenite's own
/// client rejects (docs/protocol.md, Gotchas #4). `buff_size` is `CHISEL_WS_BUFF_SIZE`
/// (`client_connect.go:93-94`); 0 keeps the default.
pub async fn ws_upgrade<S>(
    mut tcp: S,
    host_port: &str,
    path: &str,
    headers: &[(String, String)],
    buff_size: usize,
) -> io::Result<WsStream<WebSocketStream<S>>>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let key = generate_key();
    // A `Host` header from the caller (`--hostname`) replaces the default, as in Go's dialer.
    let host = headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("host"))
        .map_or(host_port, |(_, v)| v.as_str());
    let mut req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Protocol: {PROTOCOL_VERSION}\r\n"
    );
    for (name, value) in headers
        .iter()
        .filter(|(n, _)| !n.eq_ignore_ascii_case("host"))
    {
        req.push_str(&format!("{name}: {value}\r\n"));
    }
    req.push_str("\r\n");
    tcp.write_all(req.as_bytes()).await?;

    let head = read_head(&mut tcp, MAX_HEAD).await?;
    let head = String::from_utf8_lossy(&head);
    let status = head.lines().next().unwrap_or("");
    if !status.starts_with("HTTP/1.1 101") {
        return Err(bad_data(format!("websocket upgrade failed: {status}")));
    }
    let accept = derive_accept_key(key.as_bytes());
    let ok = head.lines().any(|l| {
        l.split_once(':').is_some_and(|(n, v)| {
            n.eq_ignore_ascii_case("sec-websocket-accept") && v.trim() == accept
        })
    });
    if !ok {
        return Err(bad_data("bad Sec-WebSocket-Accept"));
    }
    Ok(WsStream::new(
        WebSocketStream::from_raw_socket(tcp, Role::Client, Some(buffer_config(buff_size))).await,
    ))
}

/// Server side of the upgrade, once the caller has read the request head and found the
/// chisel subprotocol (`server_handler.go:19-31`): answers `101` (echoing the
/// subprotocol) for the client's `Sec-WebSocket-Key`, then speaks WebSocket on `stream`.
///
/// `buff_size` is `CHISEL_WS_BUFF_SIZE` (`server.go:51-52`): the read and write buffer size,
/// where 0 keeps the default.
pub async fn ws_accept<S>(
    mut stream: S,
    key: &str,
    buff_size: usize,
) -> io::Result<WsStream<WebSocketStream<S>>>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let accept = derive_accept_key(key.trim().as_bytes());
    let resp = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\nSec-WebSocket-Protocol: {PROTOCOL_VERSION}\r\n\r\n"
    );
    stream.write_all(resp.as_bytes()).await?;
    stream.flush().await?;
    Ok(WsStream::new(
        WebSocketStream::from_raw_socket(stream, Role::Server, Some(buffer_config(buff_size)))
            .await,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records every message handed to the sink, and how often it was flushed.
    #[derive(Default)]
    struct Collect {
        messages: Vec<Message>,
        flushes: usize,
    }

    impl Sink<Message> for Collect {
        type Error = WsError;
        fn poll_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), WsError>> {
            Poll::Ready(Ok(()))
        }
        fn start_send(mut self: Pin<&mut Self>, m: Message) -> Result<(), WsError> {
            self.messages.push(m);
            Ok(())
        }
        fn poll_flush(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), WsError>> {
            self.flushes += 1;
            Poll::Ready(Ok(()))
        }
        fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), WsError>> {
            Poll::Ready(Ok(()))
        }
    }

    /// Go closes the websocket on any incoming message over 512 KiB
    /// (`share/cnet/conn_ws.go:21,25`), so a large write must be split. It is split to one
    /// SSH packet (32 KiB) because Go's `wsConn.Read` re-copies a message's remainder on
    /// every short read (`conn_ws.go:61-69`).
    #[tokio::test]
    async fn large_write_is_split_into_ssh_packet_sized_messages() {
        let mut ws = WsStream::new(Collect::default());
        let data: Vec<u8> = (0..1 << 20).map(|i| (i % 251) as u8).collect();
        ws.write_all(&data).await.unwrap();
        let msgs = &ws.inner.messages;
        assert!(
            msgs.len() >= 16,
            "1 MiB went out in {} message(s)",
            msgs.len()
        );
        let mut got = Vec::new();
        for m in msgs {
            let Message::Binary(b) = m else {
                panic!("non-binary message")
            };
            assert!(b.len() <= MAX_MESSAGE, "message of {} bytes", b.len());
            got.extend_from_slice(b);
        }
        assert_eq!(got, data);
    }

    /// Go's server writes an SSH packet through a 4096-byte `bufio.Writer`: the first 4096 bytes
    /// go out as one message and the rest as another (strace of a go-go transfer: a 4100-byte
    /// frame, then 28712 or 25640). Its reader mirrors that: the transport's `bufio.Reader` reads
    /// 4096 bytes, then the rest of the packet in one read. Messages cut at those places leave
    /// `wsConn.Read` nothing to re-copy (`conn_ws.go:61-69`); one message per packet made it
    /// copy 254 MB of remainders in a 300 MB transfer. This replaces
    /// `framed_ssh_packet_is_one_message`, whose premise the trace disproved.
    #[tokio::test]
    async fn a_packet_is_cut_after_4096_bytes_like_gos_buffered_writer() {
        let mut ws = WsStream::new(Collect::default());
        ws.write_all(&vec![7u8; 32 * 1024 + 64]).await.unwrap();
        let sizes: Vec<usize> = ws
            .inner
            .messages
            .iter()
            .map(|m| match m {
                Message::Binary(b) => b.len(),
                _ => panic!("non-binary message"),
            })
            .collect();
        assert_eq!(sizes, [4096, 32 * 1024 + 64 - 4096]);
    }

    /// Writes that fit Go's 4096-byte buffer stay whole, and the next packet is cut again.
    #[tokio::test]
    async fn small_writes_are_whole_messages_and_each_packet_is_cut() {
        let mut ws = WsStream::new(Collect::default());
        ws.write_all(&[1u8; 100]).await.unwrap();
        ws.write_all(&[2u8; 5000]).await.unwrap();
        ws.write_all(&[3u8; 5000]).await.unwrap();
        let sizes: Vec<usize> = ws
            .inner
            .messages
            .iter()
            .map(|m| match m {
                Message::Binary(b) => b.len(),
                _ => panic!("non-binary message"),
            })
            .collect();
        assert_eq!(sizes, [100, 4096, 904, 4096, 904]);
    }

    /// russh flushes after each batch of packets, so a write need not flush: with one flush
    /// per message every packet costs a syscall instead of the batch sharing one.
    #[tokio::test]
    async fn write_does_not_flush() {
        let mut ws = WsStream::new(Collect::default());
        for _ in 0..4 {
            ws.write_all(&[1u8; 1000]).await.unwrap();
        }
        assert_eq!(ws.inner.flushes, 0, "writes flushed the sink");
        ws.flush().await.unwrap();
        assert_eq!(ws.inner.flushes, 1);
    }

    /// Go's dialer takes `CHISEL_WS_BUFF_SIZE` as both buffer sizes (`client_connect.go:93-94`).
    #[tokio::test]
    async fn client_upgrade_applies_the_buffer_size() {
        let (client, mut server) = tokio::io::duplex(4096);
        tokio::spawn(async move {
            let head = String::from_utf8(read_head(&mut server, MAX_HEAD).await.unwrap()).unwrap();
            let key = head
                .lines()
                .find_map(|l| l.strip_prefix("Sec-WebSocket-Key: "))
                .unwrap()
                .to_string();
            let accept = derive_accept_key(key.as_bytes());
            let resp = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
                 Sec-WebSocket-Accept: {accept}\r\n\r\n"
            );
            server.write_all(resp.as_bytes()).await.unwrap();
            std::future::pending::<()>().await;
        });
        let ws = ws_upgrade(client, "h:1", "/", &[], 4096).await.unwrap();
        let config = ws.inner.get_config();
        assert_eq!(config.read_buffer_size, 4096);
        assert_eq!(config.write_buffer_size, 4096);
    }

    /// Go's gorilla writes every message to the socket at once, so the Go peer reads message by
    /// message. tungstenite holds frames back until 128 KiB are buffered unless told otherwise,
    /// which put 64-160 KB writes on the wire; a 32 KiB message must reach the socket without a
    /// flush.
    #[tokio::test]
    async fn a_default_config_message_reaches_the_socket_unflushed() {
        let (near, mut far) = tokio::io::duplex(1 << 20);
        let mut ws = WsStream::new(
            WebSocketStream::from_raw_socket(near, Role::Server, Some(buffer_config(0))).await,
        );
        ws.write_all(&vec![7u8; 32 * 1024]).await.unwrap();
        let mut buf = vec![0u8; 64 * 1024];
        let n = tokio::time::timeout(std::time::Duration::from_millis(200), far.read(&mut buf))
            .await
            .expect("the message stayed in the websocket write buffer")
            .unwrap();
        assert!(n >= 32 * 1024, "{n} bytes written");
    }
}
