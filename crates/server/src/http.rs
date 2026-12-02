//! The server's front door (`server/server_handler.go:19-53`): reads one request head and
//! decides between a chisel WebSocket, the `--backend` reverse proxy, and chisel's own routes.

use std::net::IpAddr;
use std::sync::Arc;

use chisel_core::BUILD_VERSION;
use chisel_tunnel::PROTOCOL_VERSION;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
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
    pub async fn read<S: AsyncRead + Unpin>(stream: &mut S) -> Result<Head, String> {
        let raw = chisel_tunnel::read_head(stream, chisel_tunnel::MAX_HEAD)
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
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nSec-Websocket-Version: 13\r\n\
         Content-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(resp.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    stream.shutdown().await.map_err(|e| e.to_string())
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
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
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
    let _ = tokio::io::copy(&mut stream.take(len), &mut tokio::io::sink()).await;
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
