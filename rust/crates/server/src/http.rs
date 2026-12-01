//! The server's front door (`server/server_handler.go:19-53`): reads one request head and
//! decides between a chisel WebSocket, the `--backend` reverse proxy, and chisel's own routes.

use std::net::IpAddr;

use chisel_core::BUILD_VERSION;
use chisel_tunnel::PROTOCOL_VERSION;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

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
#[derive(Clone, Debug)]
pub struct Backend {
    host: String,
}

impl Backend {
    /// Mirrors `server.go:121-134`: the URL needs a host.
    pub fn parse(url: &str) -> Result<Backend, String> {
        let host = url
            .split_once("://")
            .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(""))
            .unwrap_or("");
        if host.is_empty() {
            return Err(format!("server: Missing protocol ({url})"));
        }
        let default_port = if url.starts_with("https://") { 443 } else { 80 };
        let host = if host.contains(':') {
            host.to_owned()
        } else {
            format!("{host}:{default_port}")
        };
        Ok(Backend { host })
    }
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
    stream.shutdown().await.map_err(|e| e.to_string())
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
    let mut upstream = TcpStream::connect(&backend.host)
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
    upstream
        .write_all(req.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    tokio::io::copy_bidirectional(&mut stream, &mut upstream)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}
