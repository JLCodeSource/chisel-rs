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
