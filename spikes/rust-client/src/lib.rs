//! Throwaway spike: russh + tokio-tungstenite client for stock Go chisel.
//!
//! Uses the shared patch-tracked russh (`rust/vendor/russh`, see CHISEL_PATCHES.md):
//! stock russh cannot read a `config` failure payload, open a `chisel` channel with
//! raw extra data, or receive a server-opened `chisel` channel with its extra data.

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

    /// Reverse tunnels: the server opens a `chisel` channel whose extra data is the
    /// destination `host:port` we must dial (tunnel_out_ssh.go:34-60).
    async fn server_channel_open_custom(
        &mut self,
        channel: russh::Channel<client::Msg>,
        typ: &str,
        data: &[u8],
        reply: client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        if typ != "chisel" {
            reply
                .reject(russh::ChannelOpenFailure::UnknownChannelType)
                .await;
            return Ok(());
        }
        let dest = String::from_utf8_lossy(data).to_string();
        match TcpStream::connect(&dest).await {
            Ok(mut dst) => {
                reply.accept().await;
                tokio::spawn(async move {
                    let mut ch = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut ch, &mut dst).await;
                });
            }
            Err(_) => reply.reject(russh::ChannelOpenFailure::ConnectFailed).await,
        }
        Ok(())
    }

    // Spike: accept any host key (chisel verifies a fingerprint; out of scope).
    async fn check_server_key(
        &mut self,
        _key: &russh::keys::PublicKeyOrCertificate,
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
fn chisel_config(remote: &str, reverse: Option<u16>) -> anyhow::Result<String> {
    let (host, port) = remote
        .rsplit_once(':')
        .ok_or_else(|| anyhow!("bad remote"))?;
    Ok(serde_json::json!({
        "Version": "0.0.0-rust-spike",
        "Remotes": [{
            "LocalHost": "127.0.0.1", "LocalPort": reverse.map_or("0".to_string(), |p| p.to_string()),
            "LocalProto": "tcp",
            "RemoteHost": host, "RemotePort": port, "RemoteProto": "tcp",
            "Socks": false, "UDPSocks": false, "Reverse": reverse.is_some(), "Stdio": false
        }]
    })
    .to_string())
}

/// Connect + authenticate over chisel's websocket transport.
async fn connect(ws_url: &str, user: &str, pass: &str) -> anyhow::Result<client::Handle<Handler>> {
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
    Ok(session)
}

/// Send chisel's `config` request for `remote` (reverse: the server listens on
/// `reverse` and tunnels to `remote` through us). `Ok(Err(text))` is the server's
/// refusal with its error message.
async fn send_config(
    session: &client::Handle<Handler>,
    remote: &str,
    reverse: Option<u16>,
) -> anyhow::Result<Result<(), String>> {
    let cfg = chisel_config(remote, reverse)?;
    match session
        .global_request("config", cfg.as_bytes())
        .await
        .context("config request")?
    {
        russh::GlobalRequestReply::Success(_) => Ok(Ok(())),
        russh::GlobalRequestReply::Failure(msg) => {
            Ok(Err(String::from_utf8_lossy(&msg).to_string()))
        }
    }
}

/// Send the config for `remote` (optionally reversed) and return the server's verdict.
pub async fn config_reply(
    ws_url: &str,
    user: &str,
    pass: &str,
    remote: &str,
    reverse: Option<u16>,
) -> anyhow::Result<Result<(), String>> {
    let session = connect(ws_url, user, pass).await?;
    send_config(&session, remote, reverse).await
}

/// Reverse tunnel: ask the server to listen on `listen_port` and forward to
/// `remote` through this client; runs until the connection ends.
pub async fn serve_reverse(
    ws_url: &str,
    user: &str,
    pass: &str,
    remote: &str,
    listen_port: u16,
    ready: tokio::sync::oneshot::Sender<Result<(), String>>,
) -> anyhow::Result<()> {
    let session = connect(ws_url, user, pass).await?;
    let verdict = send_config(&session, remote, Some(listen_port)).await?;
    let _ = ready.send(verdict);
    let _ = session.await;
    Ok(())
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
    let session = connect(ws_url, user, pass).await?;
    if let Err(msg) = send_config(&session, remote, None).await? {
        bail!("config denied: {msg}");
    }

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
