//! The server's front door (`server/server_handler.go:19-53`): reads one request head and
//! decides between a chisel WebSocket, the `--backend` reverse proxy, and chisel's own routes.

use std::io;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use chisel_core::BUILD_VERSION;
use chisel_tunnel::PROTOCOL_VERSION;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::ClientConfig;
use tokio_rustls::rustls::pki_types::ServerName;

use crate::log::info;

/// A parsed request head. Only the parts routing needs.
pub struct Head {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

impl Head {
    pub async fn read<S: AsyncRead + Unpin>(stream: &mut Prefixed<S>) -> Result<Head, String> {
        let raw = stream
            .read_head(chisel_tunnel::MAX_HEAD)
            .await
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&raw).into_owned();
        let mut lines = text.split("\r\n");
        let mut request_line = lines.next().unwrap_or("").split_whitespace();
        let method = request_line.next().unwrap_or("").to_owned();
        let target = request_line.next().unwrap_or("").to_owned();
        let headers = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(n, v)| (n.trim().to_owned(), v.trim().to_owned()))
            .collect();
        Ok(Head {
            method,
            target,
            headers,
        })
    }

    /// First value of header `name` (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn path(&self) -> &str {
        self.target.split(['?', '#']).next().unwrap_or("")
    }

    /// True if any header called `name` lists `token` (comma separated, case-insensitive),
    /// like gorilla's `tokenListContainsValue`.
    fn has_token(&self, name: &str, token: &str) -> bool {
        self.headers
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case(name))
            .flat_map(|(_, v)| v.split(','))
            .any(|t| t.trim().eq_ignore_ascii_case(token))
    }

    /// Decides what this request is (`server_handler.go:19-31`). Upgrades with another
    /// subprotocol are logged and treated as plain HTTP.
    pub fn route(&self) -> Route {
        let upgrade = self.header("Upgrade").unwrap_or("");
        if !upgrade.eq_ignore_ascii_case("websocket") {
            return Route::Plain;
        }
        let protocol = self.header("Sec-WebSocket-Protocol").unwrap_or("");
        if protocol != PROTOCOL_VERSION {
            info!(
                "ignored client connection using protocol '{protocol}', expected '{PROTOCOL_VERSION}'"
            );
            return Route::Plain;
        }
        match self.handshake_error() {
            Some(rejection) => Route::Rejected(rejection),
            None => Route::Chisel(self.header("Sec-WebSocket-Key").unwrap_or("").to_owned()),
        }
    }

    /// gorilla/websocket `Upgrader.Upgrade` checks (`server.go:128-160`) that apply here:
    /// the failing status and its reason phrase.
    fn handshake_error(&self) -> Option<(u16, &'static str)> {
        let bad = (400, "Bad Request");
        if !self.has_token("Connection", "upgrade") || !self.has_token("Upgrade", "websocket") {
            return Some(bad);
        }
        if self.method != "GET" {
            return Some((405, "Method Not Allowed"));
        }
        if !self.has_token("Sec-WebSocket-Version", "13") {
            return Some(bad);
        }
        if !is_valid_challenge_key(self.header("Sec-WebSocket-Key").unwrap_or("")) {
            return Some(bad);
        }
        None
    }
}

/// The client connection, with the bytes read past the request head (if any) replayed
/// before the socket's own.
pub struct Prefixed<S> {
    inner: S,
    /// Bytes read but not yet handed out; `buf[pos..]` is still to come.
    buf: Vec<u8>,
    pos: usize,
}

/// How much the head reader asks the socket for at a time.
const HEAD_CHUNK: usize = 4096;

impl<S: AsyncRead + Unpin> Prefixed<S> {
    pub fn new(inner: S) -> Self {
        Prefixed {
            inner,
            buf: Vec::new(),
            pos: 0,
        }
    }

    /// Reads the request head, up to and including the blank line, in chunks rather than
    /// a read per byte. Whatever came in after the head (a body, the first websocket
    /// frames) is kept and read back first.
    async fn read_head(&mut self, max: usize) -> io::Result<Vec<u8>> {
        let mut scanned = 0;
        loop {
            if let Some(at) = self.buf[scanned..]
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
            {
                let end = scanned + at + 4;
                if end > max {
                    break;
                }
                let rest = self.buf.split_off(end);
                return Ok(std::mem::replace(&mut self.buf, rest));
            }
            if self.buf.len() >= max {
                break;
            }
            scanned = self.buf.len().saturating_sub(3);
            self.buf.reserve(HEAD_CHUNK);
            if self.inner.read_buf(&mut self.buf).await? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "HTTP head too large",
        ))
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Prefixed<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = &mut *self;
        if this.pos < this.buf.len() {
            let n = buf.remaining().min(this.buf.len() - this.pos);
            buf.put_slice(&this.buf[this.pos..this.pos + n]);
            this.pos += n;
            if this.pos == this.buf.len() {
                this.buf = Vec::new();
                this.pos = 0;
            }
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut this.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Prefixed<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// Where a request goes.
pub enum Route {
    /// A chisel tunnel; carries the client's `Sec-WebSocket-Key`.
    Chisel(String),
    /// A bad chisel upgrade, answered with this status and reason phrase.
    Rejected((u16, &'static str)),
    /// Anything else: backend, `/health`, `/version` or 404.
    Plain,
}

/// A `Sec-WebSocket-Key` is the base64 of 16 bytes (`gorilla util.go:286`).
fn is_valid_challenge_key(key: &str) -> bool {
    let data = key.strip_suffix("==").unwrap_or("");
    key.len() == 24
        && data.len() == 22
        && data
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
}

/// Answers a rejected upgrade the way gorilla does: `Sec-Websocket-Version: 13` and the
/// status text as the body (`server.go:82-83`).
pub async fn reject<S: AsyncWrite + Unpin>(
    stream: &mut S,
    (status, reason): (u16, &str),
) -> Result<(), String> {
    let body = format!("{reason}\n");
    let resp = text_response(
        &format!("{status} {reason}"),
        "Sec-Websocket-Version: 13\r\n",
        &body,
    );
    stream
        .write_all(resp.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    stream.shutdown().await.map_err(|e| e.to_string())
}

/// A complete `text/plain` response that closes the connection, the shape of everything
/// the server answers itself; `extra` is any further header lines, each ending in CRLF.
fn text_response(status: &str, extra: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\n{extra}Content-Type: text/plain; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// `--backend` target: where plain HTTP requests are proxied to.
#[derive(Clone)]
pub struct Backend {
    /// The URL's host as written: what `Host:` is rewritten to.
    host: String,
    /// `host:port` to dial (the scheme's default port when none was given).
    addr: String,
    /// For `https://` backends: the TLS client and the name to verify.
    tls: Option<(TlsConnector, ServerName<'static>)>,
}

impl Backend {
    /// Mirrors `server.go:121-134`: the URL needs a host.
    pub fn parse(url: &str) -> Result<Backend, String> {
        let (scheme, rest) = url.split_once("://").unwrap_or(("", ""));
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        if host.is_empty() {
            return Err(format!("server: Missing protocol ({url})"));
        }
        let https = scheme.eq_ignore_ascii_case("https");
        let has_port = host.rsplit_once(':').is_some_and(|(h, p)| {
            !h.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) && !h.ends_with(':')
        });
        let addr = match (has_port, https) {
            (true, _) => host.to_owned(),
            (false, true) => format!("{host}:443"),
            (false, false) => format!("{host}:80"),
        };
        let tls = https.then(|| tls_for(&addr)).transpose()?;
        Ok(Backend {
            host: host.to_owned(),
            addr,
            tls,
        })
    }
}

/// A TLS client trusting the system roots (Go's default transport), verifying the backend's
/// host name.
fn tls_for(addr: &str) -> Result<(TlsConnector, ServerName<'static>), String> {
    let config = ClientConfig::builder()
        .with_root_certificates(chisel_core::tls::system_roots())
        .with_no_client_auth();
    let name = addr
        .rsplit_once(':')
        .map_or(addr, |(h, _)| h)
        .trim_matches(['[', ']']);
    let name = ServerName::try_from(name.to_owned())
        .map_err(|e| format!("server: invalid backend host ({addr}): {e}"))?;
    Ok((TlsConnector::from(Arc::new(config)), name))
}

/// Answers a non-chisel request: the backend if configured, else `/health`, `/version`, 404.
pub async fn serve_plain<S>(
    mut stream: S,
    head: Head,
    backend: Option<&Backend>,
    peer: Option<IpAddr>,
) -> Result<(), String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    if let Some(backend) = backend {
        return proxy(stream, &head, backend, peer).await;
    }
    let (status, body) = match head.path() {
        "/health" => ("200 OK", "OK\n"),
        "/version" => ("200 OK", BUILD_VERSION),
        _ => ("404 Not Found", "Not found"),
    };
    let resp = text_response(status, "", body);
    stream
        .write_all(resp.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    discard_body(&mut stream, &head).await;
    stream.shutdown().await.map_err(|e| e.to_string())
}

/// Like Go's `net/http`, which reads the rest of a request body the handler left unread
/// (up to 256 KiB) before it finishes the request: a client that stalls mid-body keeps the
/// request in flight, which is what the shutdown drain waits for.
async fn discard_body<S: AsyncRead + Unpin>(stream: &mut S, head: &Head) {
    const MAX_DISCARD: u64 = 256 << 10;
    let len = head
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0)
        .min(MAX_DISCARD);
    let _ = chisel_tunnel::stats::copy_one_way(&mut stream.take(len), &mut tokio::io::sink()).await;
}

/// Forwards the request with `Host` rewritten to the backend's (`server.go:132-136`), then
/// pipes bytes both ways until either side closes.
async fn proxy<S>(
    mut stream: S,
    head: &Head,
    backend: &Backend,
    peer: Option<IpAddr>,
) -> Result<(), String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let tcp = chisel_tunnel::tcp::connect(&backend.addr)
        .await
        .map_err(|e| e.to_string())?;
    let upgrading = head.header("Upgrade").is_some();
    let mut req = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\n",
        head.method, head.target, backend.host
    );
    for (name, value) in &head.headers {
        let skip = name.eq_ignore_ascii_case("host")
            || (!upgrading && name.eq_ignore_ascii_case("connection"));
        if !skip {
            req.push_str(&format!("{name}: {value}\r\n"));
        }
    }
    if let Some(ip) = peer {
        req.push_str(&format!("X-Forwarded-For: {ip}\r\n"));
    }
    if !upgrading {
        req.push_str("Connection: close\r\n");
    }
    req.push_str("\r\n");
    match &backend.tls {
        Some((connector, name)) => {
            let upstream = connector
                .connect(name.clone(), tcp)
                .await
                .map_err(|e| e.to_string())?;
            pipe(&mut stream, upstream, &req).await
        }
        None => pipe(&mut stream, tcp, &req).await,
    }
}

/// Sends `req` upstream, then copies both ways until either side closes.
async fn pipe<C, U>(client: &mut C, mut upstream: U, req: &str) -> Result<(), String>
where
    C: AsyncRead + AsyncWrite + Unpin,
    U: AsyncRead + AsyncWrite + Unpin,
{
    upstream
        .write_all(req.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    chisel_tunnel::stats::copy_both(client, &mut upstream)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A client socket that hands out `data` at most `chunk` bytes per read and counts reads.
    struct Socket {
        data: Vec<u8>,
        pos: usize,
        chunk: usize,
        reads: usize,
    }

    impl Socket {
        fn new(data: Vec<u8>, chunk: usize) -> Prefixed<Socket> {
            Prefixed::new(Socket {
                data,
                pos: 0,
                chunk,
                reads: 0,
            })
        }
    }

    impl AsyncRead for Socket {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            self.reads += 1;
            let n = buf
                .remaining()
                .min(self.chunk)
                .min(self.data.len() - self.pos);
            buf.put_slice(&self.data[self.pos..self.pos + n]);
            self.pos += n;
            Poll::Ready(Ok(()))
        }
    }

    const UPGRADE: &str = "GET / HTTP/1.1\r\nHost: example.com\r\nUpgrade: websocket\r\n\r\n";
    /// A websocket frame the client sent right behind its head.
    const FRAME: &[u8] = b"\x82\x05hello";

    async fn rest<S: AsyncRead + Unpin>(stream: &mut Prefixed<S>) -> Vec<u8> {
        let mut rest = Vec::new();
        stream.read_to_end(&mut rest).await.unwrap();
        rest
    }

    #[test]
    fn text_responses_keep_their_exact_bytes() {
        assert_eq!(
            text_response("404 Not Found", "", "Not found"),
            "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain; charset=utf-8\r\n\
             Content-Length: 9\r\nConnection: close\r\n\r\nNot found"
        );
        assert_eq!(
            text_response(
                "400 Bad Request",
                "Sec-Websocket-Version: 13\r\n",
                "Bad Request\n"
            ),
            "HTTP/1.1 400 Bad Request\r\nSec-Websocket-Version: 13\r\n\
             Content-Type: text/plain; charset=utf-8\r\nContent-Length: 12\r\n\
             Connection: close\r\n\r\nBad Request\n"
        );
    }

    #[tokio::test]
    async fn head_is_read_in_one_read_not_one_per_byte() {
        let mut stream = Socket::new([UPGRADE.as_bytes(), FRAME].concat(), usize::MAX);
        let head = Head::read(&mut stream).await.unwrap();
        assert_eq!(head.header("Upgrade"), Some("websocket"));
        assert_eq!(
            stream.inner.reads,
            1,
            "reads to get a {}-byte head",
            UPGRADE.len()
        );
        assert_eq!(rest(&mut stream).await, FRAME);
    }

    #[tokio::test]
    async fn bytes_after_a_head_split_across_reads_reach_the_websocket() {
        for chunk in 1..=UPGRADE.len() + FRAME.len() {
            let mut stream = Socket::new([UPGRADE.as_bytes(), FRAME].concat(), chunk);
            let head = Head::read(&mut stream).await.unwrap();
            assert_eq!(head.header("Host"), Some("example.com"), "chunk {chunk}");
            assert_eq!(rest(&mut stream).await, FRAME, "chunk {chunk}");
        }
    }

    #[tokio::test]
    async fn an_oversized_head_is_refused() {
        let endless = vec![b'a'; chisel_tunnel::MAX_HEAD + 1];
        let mut stream = Socket::new(endless, 4096);
        assert_eq!(
            Head::read(&mut stream).await.err().as_deref(),
            Some("HTTP head too large")
        );
    }

    #[tokio::test]
    async fn a_connection_closed_mid_head_is_an_error() {
        let mut stream = Socket::new(b"GET / HTTP/1.1\r\n".to_vec(), usize::MAX);
        assert!(Head::read(&mut stream).await.is_err());
    }
}
