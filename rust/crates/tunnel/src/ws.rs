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
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::Role;

/// The WebSocket subprotocol and SSH banner infix (`share/version.go:12`).
pub const PROTOCOL_VERSION: &str = "chisel-v3";

type WsError = tokio_tungstenite::tungstenite::Error;

/// Adapts a WebSocket of binary messages to a byte stream (Go's `cnet.wsConn`).
pub struct WsStream<S> {
    inner: S,
    buf: Vec<u8>,
    pos: usize,
}

impl<S> WsStream<S> {
    pub fn new(inner: S) -> Self {
        Self {
            inner,
            buf: Vec::new(),
            pos: 0,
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
                    self.buf = b.to_vec();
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
        Pin::new(&mut self.inner)
            .start_send(Message::Binary(data.to_vec().into()))
            .map_err(io_err)?;
        // russh does not always flush after a write, so flush eagerly. A pending flush
        // is finished by the next poll_write/poll_flush.
        let _ = Pin::new(&mut self.inner).poll_flush(cx);
        Poll::Ready(Ok(data.len()))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx).map_err(io_err)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_close(cx).map_err(io_err)
    }
}

fn bad_data(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// Connects over TCP and performs the chisel WebSocket upgrade.
///
/// `host_port` is `host:port`, `path` the request path. `headers` are extra request
/// headers (`--header`). The upgrade is done by hand: Go's server accepts
/// `Sec-WebSocket-Protocol: chisel-v3` but never echoes it, which tungstenite's own
/// client rejects (docs/protocol.md, Gotchas #4).
pub async fn ws_connect(
    host_port: &str,
    path: &str,
    headers: &[(String, String)],
) -> io::Result<WsStream<WebSocketStream<TcpStream>>> {
    let tcp = TcpStream::connect(host_port).await?;
    ws_upgrade(tcp, host_port, path, headers).await
}

/// [`ws_connect`] over TLS (`wss://`): the handshake uses `config` and verifies `server_name`.
pub async fn ws_connect_tls(
    host_port: &str,
    server_name: ServerName<'static>,
    config: Arc<ClientConfig>,
    path: &str,
    headers: &[(String, String)],
) -> io::Result<WsStream<WebSocketStream<TlsStream<TcpStream>>>> {
    let tcp = TcpStream::connect(host_port).await?;
    ws_upgrade_tls(tcp, host_port, server_name, config, path, headers).await
}

/// The upgrade over an already-connected `tcp` (e.g. one tunnelled through a proxy).
pub async fn ws_upgrade<S>(
    tcp: S,
    host_port: &str,
    path: &str,
    headers: &[(String, String)],
) -> io::Result<WsStream<WebSocketStream<S>>>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    upgrade(tcp, host_port, path, headers).await
}

/// [`ws_upgrade`] after a TLS handshake over `tcp`.
pub async fn ws_upgrade_tls(
    tcp: TcpStream,
    host_port: &str,
    server_name: ServerName<'static>,
    config: Arc<ClientConfig>,
    path: &str,
    headers: &[(String, String)],
) -> io::Result<WsStream<WebSocketStream<TlsStream<TcpStream>>>> {
    let tls = TlsConnector::from(config).connect(server_name, tcp).await?;
    upgrade(tls, host_port, path, headers).await
}

async fn upgrade<S>(
    mut tcp: S,
    host_port: &str,
    path: &str,
    headers: &[(String, String)],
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

    // Read byte-wise so no websocket frame bytes are consumed with the headers.
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(tcp.read_u8().await?);
    }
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
        WebSocketStream::from_raw_socket(tcp, Role::Client, None).await,
    ))
}

/// Server side of the upgrade: only `Sec-WebSocket-Protocol: chisel-v3` is accepted
/// (`server_handler.go:19-31`), and echoed back.
pub async fn ws_accept<S>(stream: S) -> io::Result<WsStream<WebSocketStream<S>>>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    #[allow(clippy::result_large_err)] // tungstenite fixes the callback's Err type
    let check = |req: &Request, mut resp: Response| -> Result<Response, ErrorResponse> {
        let ok = req
            .headers()
            .get("Sec-WebSocket-Protocol")
            .is_some_and(|v| v.as_bytes() == PROTOCOL_VERSION.as_bytes());
        if !ok {
            return Err(ErrorResponse::new(Some("Not found".into())));
        }
        resp.headers_mut().insert(
            "Sec-WebSocket-Protocol",
            HeaderValue::from_static(PROTOCOL_VERSION),
        );
        Ok(resp)
    };
    let ws = tokio_tungstenite::accept_hdr_async(stream, check)
        .await
        .map_err(io_err)?;
    Ok(WsStream::new(ws))
}
