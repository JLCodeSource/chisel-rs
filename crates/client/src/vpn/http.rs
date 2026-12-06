//! Userspace mode's HTTP proxy (0007 §8, crs-10g.3): each `CONNECT host:port` becomes a
//! `vpn-tcp@D` flow through [`Vpn::connect`], for apps that speak HTTP proxies but not SOCKS5.

use std::io;
use std::sync::Arc;

use chisel_tunnel::Prefixed;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::Vpn;
use crate::log::debug;

/// The largest request head the proxy reads.
const MAX_HEAD: usize = 16 * 1024;

/// The status line a failed or refused request is answered with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Status(pub u16, pub &'static str);

const BAD_REQUEST: Status = Status(400, "Bad Request");

/// Serve the proxy on `listener` until it fails; dropping the future ends every connection.
pub(crate) async fn serve(listener: TcpListener, vpn: Arc<Vpn>) {
    let mut conns = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            accepted = chisel_tunnel::tcp::accept(&listener) => match accepted {
                Ok(conn) => {
                    let vpn = vpn.clone();
                    conns.spawn(async move {
                        if let Err(e) = proxy(conn, &vpn).await {
                            debug!(vpn.log, "VPN: HTTP proxy: {e}");
                        }
                    });
                }
                Err(e) => {
                    debug!(vpn.log, "VPN: HTTP proxy accept: {e}");
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            },
            Some(_) = conns.join_next() => {}
        }
    }
}

/// One connection: its `CONNECT` as a flow, then the bytes both ways. Bytes the client sent
/// after the head are kept for the flow.
async fn proxy(conn: TcpStream, vpn: &Vpn) -> io::Result<()> {
    let mut conn = Prefixed::new(conn);
    let head = match conn.read_head(MAX_HEAD).await {
        Ok(head) => head,
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            return respond(&mut conn, BAD_REQUEST).await;
        }
        Err(e) => return Err(e),
    };
    let (host, port) = match parse_connect(&head) {
        Ok(target) => target,
        Err(status) => return respond(&mut conn, status).await,
    };
    let opened = match vpn.resolve(&host, port).await {
        Ok(dst) => vpn.connect(dst).await,
        Err(e) => Err(e),
    };
    let mut flow = match opened {
        Ok(flow) => flow,
        Err(e) => {
            debug!(vpn.log, "VPN: HTTP proxy CONNECT {host}:{port}: {e}");
            return respond(&mut conn, status_for(&e)).await;
        }
    };
    conn.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
        .await?;
    chisel_tunnel::stats::copy_both(&mut conn, &mut flow).await?;
    Ok(())
}

/// Answer with `status` and close.
async fn respond<W: AsyncWrite + Unpin>(
    conn: &mut W,
    Status(code, reason): Status,
) -> io::Result<()> {
    let response =
        format!("HTTP/1.1 {code} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    conn.write_all(response.as_bytes()).await?;
    conn.shutdown().await
}

/// The `host` and `port` of a `CONNECT` request's head, or the status to refuse it with.
pub(crate) fn parse_connect(head: &[u8]) -> Result<(String, u16), Status> {
    let head = std::str::from_utf8(head).map_err(|_| BAD_REQUEST)?;
    let line = head.lines().next().unwrap_or_default();
    let [method, target, version] = line.split(' ').collect::<Vec<_>>()[..] else {
        return Err(BAD_REQUEST);
    };
    if !version.starts_with("HTTP/") {
        return Err(BAD_REQUEST);
    }
    if method != "CONNECT" {
        return Err(Status(405, "Method Not Allowed"));
    }
    let (host, port) = target.rsplit_once(':').ok_or(BAD_REQUEST)?;
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    let port = port.parse().map_err(|_| BAD_REQUEST)?;
    if host.is_empty() {
        return Err(BAD_REQUEST);
    }
    Ok((host.to_owned(), port))
}

/// The status that names why a flow did not open.
pub(crate) fn status_for(e: &io::Error) -> Status {
    match e.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::NetworkUnreachable => {
            Status(403, "Forbidden")
        }
        io::ErrorKind::TimedOut => Status(504, "Gateway Timeout"),
        io::ErrorKind::NotConnected => Status(503, "Service Unavailable"),
        _ => Status(502, "Bad Gateway"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connect_names_its_host_and_port() {
        let ok = |head: &str| parse_connect(head.as_bytes()).unwrap();
        assert_eq!(
            ok("CONNECT db.example.org:5432 HTTP/1.1\r\nHost: db.example.org:5432\r\n\r\n"),
            ("db.example.org".into(), 5432)
        );
        assert_eq!(
            ok("CONNECT 10.0.0.5:443 HTTP/1.0\r\n\r\n"),
            ("10.0.0.5".into(), 443)
        );
        assert_eq!(
            ok("CONNECT [fd00::5]:22 HTTP/1.1\r\n\r\n"),
            ("fd00::5".into(), 22)
        );
    }

    #[test]
    fn other_requests_are_refused_with_a_status() {
        let refused = |head: &str| parse_connect(head.as_bytes()).unwrap_err();
        assert_eq!(
            refused("GET http://example.org/ HTTP/1.1\r\n\r\n"),
            Status(405, "Method Not Allowed")
        );
        for bad in [
            "CONNECT example.org HTTP/1.1\r\n\r\n",
            "CONNECT example.org:http HTTP/1.1\r\n\r\n",
            "CONNECT :80 HTTP/1.1\r\n\r\n",
            "CONNECT\r\n\r\n",
            "\u{ff}\r\n\r\n",
        ] {
            assert_eq!(refused(bad), Status(400, "Bad Request"), "{bad:?}");
        }
    }

    #[test]
    fn each_flow_error_has_its_status() {
        let status = |kind| status_for(&io::Error::new(kind, "x")).0;
        assert_eq!(status(io::ErrorKind::PermissionDenied), 403);
        assert_eq!(status(io::ErrorKind::NetworkUnreachable), 403);
        assert_eq!(status(io::ErrorKind::TimedOut), 504);
        assert_eq!(status(io::ErrorKind::ConnectionRefused), 502);
        assert_eq!(status(io::ErrorKind::NotFound), 502);
        assert_eq!(status(io::ErrorKind::NotConnected), 503);
    }
}
