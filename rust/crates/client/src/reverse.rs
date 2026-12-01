//! The client side of a reverse (`R:`) tunnel connection (Go `handleSSHChannel`,
//! `tunnel_out_ssh.go`).

use chisel_core::remote::l4_proto;
use chisel_tunnel::udp::Limits;
use russh::Channel;
use russh::ChannelOpenFailure;
use russh::client::{ChannelOpenHandle, Msg};

use crate::log::debug;
use chisel_tunnel::stats::{ConnCount, size_str};

/// Dial `target` before accepting the channel, so a dead target is a refused channel rather than
/// a connection that opens and drops (Go: `ConnectionFailed`); then pipe both ways.
pub async fn serve(
    channel: Channel<Msg>,
    reply: ChannelOpenHandle,
    target: String,
    conns: &ConnCount,
) {
    let (target, proto) = l4_proto(&target);
    if proto == "udp" {
        reply.accept().await;
        let limits = Limits::from_env(&|k| std::env::var(k).ok());
        let _ = chisel_tunnel::udp::handle(channel.into_stream(), &target, limits).await;
        return;
    }
    match chisel_tunnel::tcp::connect(&target).await {
        Ok(mut conn) => {
            reply.accept().await;
            let n = conns.new_conn();
            conns.open();
            debug!("tun: conn#{n}: Open {conns}");
            let (sent, received) =
                chisel_tunnel::stats::pipe(&mut channel.into_stream(), &mut conn).await;
            debug!(
                "tun: conn#{n}: sent {} received {}",
                size_str(sent),
                size_str(received)
            );
            conns.close();
            debug!("tun: conn#{n}: Close {conns}");
        }
        Err(e) => {
            debug!("tun: Failed to dial {target}: {e}");
            reply.reject(ChannelOpenFailure::ConnectFailed).await;
        }
    }
}
