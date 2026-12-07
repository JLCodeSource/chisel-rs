//! Userspace mode's HTTP proxy (0007 §8, crs-10g.3): each `CONNECT host:port` becomes a
//! `vpn-tcp@D` flow through [`Vpn::connect`], for apps that speak HTTP proxies but not SOCKS5.

use std::io;
use std::sync::Arc;

use chisel_tunnel::Prefixed;
use chisel_tunnel::http_connect::{BAD_REQUEST, MAX_HEAD, Status, parse_connect, respond};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};

use super::Vpn;
use crate::log::debug;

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
    let mut flow = match vpn.connect_to(&host, port).await {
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
