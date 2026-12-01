//! The server's front door (`server/server_handler.go:19-53`): reads one request head and
//! decides between a chisel WebSocket, the `--backend` reverse proxy, and chisel's own routes.

use std::net::IpAddr;

use chisel_core::BUILD_VERSION;
use chisel_tunnel::PROTOCOL_VERSION;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::log::info;

/// Longest request head accepted before the connection is dropped.
const MAX_HEAD: usize = 64 * 1024;

/// A parsed request head. Only the parts routing needs.
pub struct Head {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

impl Head {
    /// Reads byte-wise up to the blank line, so no body or WebSocket frame bytes are consumed.
    pub async fn read<S: AsyncRead + Unpin>(stream: &mut S) -> Result<Head, String> {
        let mut raw = Vec::new();
        while !raw.ends_with(b"\r\n\r\n") {
            if raw.len() >= MAX_HEAD {
                return Err("request head too large".into());
            }
            raw.push(stream.read_u8().await.map_err(|e| e.to_string())?);
        }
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

    /// The `Sec-WebSocket-Key` of a chisel upgrade (`websocket` + the chisel subprotocol);
    /// other upgrades are logged and treated as plain HTTP (`server_handler.go:19-31`).
    pub fn chisel_upgrade_key(&self) -> Option<&str> {
        let upgrade = self.header("Upgrade").unwrap_or("");
        if !upgrade.eq_ignore_ascii_case("websocket") {
            return None;
        }
        let protocol = self.header("Sec-WebSocket-Protocol").unwrap_or("");
        if protocol == PROTOCOL_VERSION {
            return self.header("Sec-WebSocket-Key");
        }
        info!(
            "ignored client connection using protocol '{protocol}', expected '{PROTOCOL_VERSION}'"
        );
        None
    }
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
