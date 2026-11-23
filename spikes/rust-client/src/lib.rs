//! Throwaway spike: russh + tokio-tungstenite client for stock Go chisel.
//!
//! russh is vendored (vendor/russh) with a small patch adding
//! `Handle::global_request` and `Handle::channel_open_custom`, because stock
//! russh cannot send chisel's `config` global request or open a `chisel`
//! channel with raw extra data.

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use anyhow::{anyhow, bail, Context as _};
use futures_util::{Sink, Stream};
use russh::client;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::handshake::client::generate_key;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::Role;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

pub const PROTOCOL_VERSION: &str = "chisel-v3";

/// Adapts a websocket (binary messages) to a byte stream, like Go's cnet.wsConn.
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

fn io_err<E: std::fmt::Display>(e: E) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

impl<S> AsyncRead for WsStream<S>
where
    S: Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        out: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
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
                Poll::Ready(None) => return Poll::Ready(Ok(())),
                Poll::Ready(Some(Err(e))) => return Poll::Ready(Err(io_err(e))),
                Poll::Ready(Some(Ok(Message::Binary(b)))) => {
                    self.buf = b.to_vec();
                    self.pos = 0;
                }
                Poll::Ready(Some(Ok(Message::Close(_)))) => return Poll::Ready(Ok(())),
                Poll::Ready(Some(Ok(_))) => {}
            }
        }
    }
}

impl<S> AsyncWrite for WsStream<S>
where
    S: Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match Pin::new(&mut self.inner).poll_ready(cx) {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(Err(e)) => return Poll::Ready(Err(io_err(e))),
            Poll::Ready(Ok(())) => {}
        }
        Pin::new(&mut self.inner)
            .start_send(Message::Binary(data.to_vec().into()))
            .map_err(io_err)?;
        // flush eagerly: russh does not always flush after write()
        let _ = Pin::new(&mut self.inner).poll_flush(cx);
        Poll::Ready(Ok(data.len()))
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx).map_err(io_err)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_close(cx).map_err(io_err)
    }
}

struct Handler;

impl client::Handler for Handler {
    type Error = russh::Error;
    // Spike: accept any host key (chisel verifies a fingerprint; out of scope).
    async fn check_server_key(
        &mut self,
        _key: &russh::keys::PublicKey,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

/// Manual websocket upgrade. The Go chisel server (gorilla/websocket with no
/// `Upgrader.Subprotocols`) accepts `Sec-WebSocket-Protocol: chisel-v3` but
/// never echoes it back; tungstenite's `connect_async` rejects that response
/// ("Server sent no subprotocol"), so we do the HTTP upgrade ourselves and
/// hand the raw socket to tungstenite.
async fn ws_connect_chisel(url: &str) -> anyhow::Result<WebSocketStream<TcpStream>> {
    let rest = url
        .strip_prefix("ws://")
        .ok_or_else(|| anyhow!("spike supports ws:// only"))?;
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let mut tcp = TcpStream::connect(hostport).await?;
    let key = generate_key();
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {hostport}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: {PROTOCOL_VERSION}\r\n\r\n"
    );
    tcp.write_all(req.as_bytes()).await?;
    // read response headers byte-wise so no websocket frame bytes are consumed
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(tcp.read_u8().await?);
    }
    let head = String::from_utf8_lossy(&head).to_string();
    if !head.starts_with("HTTP/1.1 101") {
        bail!("upgrade failed: {}", head.lines().next().unwrap_or(""));
    }
    let accept = derive_accept_key(key.as_bytes());
    if !head.lines().any(|l| {
        l.to_ascii_lowercase().starts_with("sec-websocket-accept:") && l.trim().ends_with(&accept)
    }) {
        bail!("bad Sec-WebSocket-Accept");
    }
    Ok(WebSocketStream::from_raw_socket(tcp, Role::Client, None).await)
}

/// chisel config: JSON `{"Version":..,"Remotes":[Remote..]}`; Go's Remote has no json tags.
fn chisel_config(remote: &str) -> anyhow::Result<String> {
    let (host, port) = remote
        .rsplit_once(':')
        .ok_or_else(|| anyhow!("bad remote"))?;
    Ok(serde_json::json!({
        "Version": "0.0.0-rust-spike",
        "Remotes": [{
            "LocalHost": "127.0.0.1", "LocalPort": "0", "LocalProto": "",
            "RemoteHost": host, "RemotePort": port, "RemoteProto": "",
            "Socks": false, "UDPSocks": false, "Reverse": false, "Stdio": false
        }]
    })
    .to_string())
}

/// Connect to `ws_url`, authenticate, send the chisel config with `remote`,
/// open a "chisel" channel to `remote`, write `payload` and return the echo.
pub async fn connect_and_echo(
    ws_url: &str,
    user: &str,
    pass: &str,
    remote: &str,
    payload: &[u8],
) -> anyhow::Result<Vec<u8>> {
    let ws = ws_connect_chisel(ws_url).await.context("ws connect")?;
    let stream = WsStream::new(ws);

    let config = Arc::new(client::Config::default());
    let mut session = client::connect_stream(config, stream, Handler)
        .await
        .context("ssh handshake")?;
    let auth = session
        .authenticate_password(user, pass)
        .await
        .context("auth")?;
    if !auth.success() {
        bail!("authentication failed");
    }

    let cfg = chisel_config(remote)?;
    session
        .global_request("config", cfg.as_bytes())
        .await
        .context("config request denied")?;

    let chan = session
        .channel_open_custom("chisel", remote.as_bytes())
        .await
        .context("open chisel channel")?;
    let mut stream = chan.into_stream();
    stream.write_all(payload).await?;
    let mut out = vec![0u8; payload.len()];
    stream.read_exact(&mut out).await?;
    Ok(out)
}
