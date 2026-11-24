//! The client side of a reverse (`R:`) tunnel connection (Go `handleSSHChannel`,
//! `tunnel_out_ssh.go`).

use russh::Channel;
use russh::ChannelOpenFailure;
use russh::client::{ChannelOpenHandle, Msg};
use tokio::net::TcpStream;

use crate::log::debug;

/// Dial `target` before accepting the channel, so a dead target is a refused channel rather than
/// a connection that opens and drops (Go: `ConnectionFailed`); then pipe both ways.
pub async fn serve(channel: Channel<Msg>, reply: ChannelOpenHandle, target: String) {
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
