//! Reverse remotes (`R:`): the server listens, the client dials.

use chisel_core::remote::Remote;
use russh::server;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};

/// Go's `Remote.CanListen` for TCP: can the local address be bound right now?
pub fn can_listen(remote: &Remote) -> bool {
    std::net::TcpListener::bind(remote.local()).is_ok()
}

/// Listen for a reverse remote and tunnel each connection to the client over a
/// server-opened `chisel` channel whose extra data is the destination
/// (`tunnel_in_proxy.go:174`).
pub async fn bind_reverse(handle: server::Handle, remote: Remote) {
    let Ok(listener) = TcpListener::bind(remote.local()).await else {
        return;
    };
    let dest = remote.remote();
    while let Ok((conn, _)) = listener.accept().await {
        let handle = handle.clone();
        let dest = dest.clone();
        tokio::spawn(async move {
            let Ok(chan) = handle.channel_open_custom("chisel", dest.as_bytes()).await else {
                return;
            };
            pipe(chan.into_stream(), conn).await;
        });
    }
}

/// Copy both ways until either side finishes (Go's `cio.Pipe`).
pub async fn pipe(mut channel: impl AsyncRead + AsyncWrite + Unpin, mut tcp: TcpStream) {
    let _ = tokio::io::copy_bidirectional(&mut channel, &mut tcp).await;
}
