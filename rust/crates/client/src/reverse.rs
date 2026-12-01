//! The client side of a reverse (`R:`) tunnel connection (Go `handleSSHChannel`,
//! `tunnel_out_ssh.go`).

use chisel_core::remote::l4_proto;
use chisel_tunnel::udp::Limits;
use russh::Channel;
use russh::ChannelOpenFailure;
use russh::client::{ChannelOpenHandle, Msg};
use tokio::net::TcpStream;

use crate::log::debug;

/// Dial `target` before accepting the channel, so a dead target is a refused channel rather than
/// a connection that opens and drops (Go: `ConnectionFailed`); then pipe both ways.
pub async fn serve(channel: Channel<Msg>, reply: ChannelOpenHandle, target: String) {
    let (target, proto) = l4_proto(&target);
    if proto == "udp" {
        reply.accept().await;
        let limits = Limits::from_env(&|k| std::env::var(k).ok());
        let _ = chisel_tunnel::udp::handle(channel.into_stream(), &target, limits).await;
        return;
    }
    match TcpStream::connect(&target).await {
        Ok(mut conn) => {
            reply.accept().await;
            let _ = tokio::io::copy_bidirectional(&mut conn, &mut channel.into_stream()).await;
        }
        Err(e) => {
            debug!("Failed to dial {target}: {e}");
            reply.reject(ChannelOpenFailure::ConnectFailed).await;
        }
    }
}
