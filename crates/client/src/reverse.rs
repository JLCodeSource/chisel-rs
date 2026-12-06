//! The client side of a reverse (`R:`) tunnel connection (Go `handleSSHChannel`,
//! `tunnel_out_ssh.go`).

use chisel_core::remote::l4_proto;
use chisel_tunnel::udp::Limits;
use russh::Channel;
use russh::client::{ChannelOpenHandle, Msg};

use crate::log::debug;
use chisel_core::log::Logger;
use chisel_tunnel::stats::ConnCount;

/// Dial `target` before accepting the channel, so a dead target is a refused channel rather than
/// a connection that opens and drops (Go: `ConnectionFailed`); then pipe both ways.
pub async fn serve(
    log: Logger,
    channel: Channel<Msg>,
    reply: ChannelOpenHandle,
    target: String,
    conns: &ConnCount,
    dial_timeout: std::time::Duration,
) {
    let (target, proto) = l4_proto(&target);
    if proto == "udp" {
        reply.accept().await;
        let limits = Limits::from_env(&|k| std::env::var(k).ok());
        let _ = chisel_tunnel::udp::handle(channel.into_stream(), &target, limits).await;
        return;
    }
    match chisel_tunnel::tcp::connect_within(&target, dial_timeout).await {
        Ok(mut conn) => {
            reply.accept().await;
            chisel_tunnel::stats::counted_pipe(conns, &mut channel.into_stream(), &mut conn, |l| {
                debug!(log, "tun: {l}");
            })
            .await;
        }
        Err(e) => {
            debug!(log, "tun: Failed to dial {target}: {e}");
            reply
                .reject(chisel_tunnel::tcp::connect_failed(&target, &e))
                .await;
        }
    }
}

/// A reverse `/udp` mapping's channel (decision 0011 §4): one peer's datagrams in the
/// `vpn-udp@D` framing, relayed through a socket connected to `target`, until either end
/// stops or the flow is idle for `CHISEL_UDP_DEADLINE`.
pub async fn serve_udp_flow(
    log: Logger,
    channel: Channel<Msg>,
    reply: ChannelOpenHandle,
    target: String,
) {
    let socket = match connected_udp(&target).await {
        Ok(socket) => socket,
        Err(e) => {
            debug!(log, "tun: Failed to reach {target}: {e}");
            reply
                .reject(chisel_tunnel::tcp::connect_failed(&target, &e))
                .await;
            return;
        }
    };
    reply.accept().await;
    let limits = Limits::from_env(&|k| std::env::var(k).ok());
    chisel_tunnel::udp_flows::serve_connected(channel.into_stream(), socket, limits).await;
}

/// A UDP socket connected to the first address `target` resolves to.
async fn connected_udp(target: &str) -> std::io::Result<tokio::net::UdpSocket> {
    let addr = tokio::net::lookup_host(target)
        .await?
        .next()
        .ok_or_else(|| std::io::Error::other("no addresses"))?;
    let any: std::net::IpAddr = match addr {
        std::net::SocketAddr::V4(_) => std::net::Ipv4Addr::UNSPECIFIED.into(),
        std::net::SocketAddr::V6(_) => std::net::Ipv6Addr::UNSPECIFIED.into(),
    };
    let socket = chisel_tunnel::udp::bind(std::net::SocketAddr::new(any, 0)).await?;
    socket.connect(addr).await?;
    Ok(socket)
}
