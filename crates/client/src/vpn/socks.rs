//! Userspace mode's SOCKS5 proxy (0007 §8, crs-10g.3): each `CONNECT` becomes a `vpn-tcp@D`
//! flow through [`Vpn::connect`], so apps reach the VPN with no device and no privileges.

use std::io;
use std::sync::Arc;

use chisel_tunnel::socks::{self, Target};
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
                    conns.spawn(handle(conn, vpn.clone()));
                }
                Err(e) => {
                    debug!(vpn.log, "VPN: SOCKS5 accept: {e}");
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            },
            Some(_) = conns.join_next() => {}
        }
    }
}

/// One SOCKS5 connection: its `CONNECT` as a flow, then the bytes both ways.
async fn handle(mut conn: TcpStream, vpn: Arc<Vpn>) {
    if let Err(e) = proxy(&mut conn, &vpn).await {
        debug!(vpn.log, "VPN: SOCKS5: {e}");
    }
}

async fn proxy(conn: &mut TcpStream, vpn: &Vpn) -> io::Result<()> {
    let dst = match socks::accept(conn).await? {
        Target::Ip(dst) => dst,
        Target::Domain(name, port) => {
            socks::reply(conn, socks::ADDRESS_NOT_SUPPORTED, None).await?;
            return Err(io::Error::other(format!(
                "{name}:{port}: names are not resolved through the VPN"
            )));
        }
    };
    let mut flow = match vpn.connect(dst).await {
        Ok(flow) => flow,
        Err(e) => {
            socks::reply(conn, reply_code(&e), None).await?;
            return Err(e);
        }
    };
    socks::reply(conn, socks::SUCCESS, None).await?;
    chisel_tunnel::stats::copy_both(conn, &mut flow).await?;
    Ok(())
}

/// The SOCKS5 reply that names why a flow did not open.
fn reply_code(e: &io::Error) -> u8 {
    match e.kind() {
        io::ErrorKind::NetworkUnreachable => socks::NETWORK_UNREACHABLE,
        io::ErrorKind::PermissionDenied => socks::NOT_ALLOWED,
        io::ErrorKind::ConnectionRefused => socks::CONNECTION_REFUSED,
        io::ErrorKind::HostUnreachable | io::ErrorKind::TimedOut => socks::HOST_UNREACHABLE,
        _ => socks::GENERAL_FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_flow_error_has_its_reply() {
        let code = |kind| reply_code(&io::Error::new(kind, "x"));
        assert_eq!(code(io::ErrorKind::NetworkUnreachable), 3);
        assert_eq!(code(io::ErrorKind::PermissionDenied), 2);
        assert_eq!(code(io::ErrorKind::ConnectionRefused), 5);
        assert_eq!(code(io::ErrorKind::HostUnreachable), 4);
        assert_eq!(code(io::ErrorKind::TimedOut), 4);
        assert_eq!(code(io::ErrorKind::NotConnected), 1);
    }
}
