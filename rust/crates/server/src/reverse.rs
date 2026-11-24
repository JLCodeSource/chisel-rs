//! Reverse remotes (`R:`): the server listens, the client dials.

use chisel_core::remote::Remote;
use russh::Disconnect;
use russh::server;

use crate::log::info;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;

/// Go's `Remote.CanListen` for TCP: can the local address be bound right now?
pub fn can_listen(remote: &Remote) -> bool {
    std::net::TcpListener::bind(remote.local()).is_ok()
}

/// Bind the local side of a reverse remote.
pub async fn listen(remote: &Remote) -> std::io::Result<TcpListener> {
    TcpListener::bind(remote.local()).await
}

/// Listen for a reverse remote and tunnel each connection to the client over a
/// server-opened `chisel` channel whose extra data is the destination
/// (`tunnel_in_proxy.go:174`). Runs until the task is aborted; a bind failure
/// closes the session, as in Go (`server_handler.go:160-175`).
pub async fn bind_reverse(handle: server::Handle, remote: Remote) {
    let listener = match listen(&remote).await {
        Ok(listener) => listener,
        Err(e) => {
            info!("session: reverse listen on {} failed: {e}", remote.local());
            let _ = handle
                .disconnect(Disconnect::ByApplication, e.to_string(), String::new())
                .await;
            return;
        }
    };
    let dest = remote.remote();
    // Dropped (aborting every tunnelled connection) when this task is aborted.
    let mut conns = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((conn, _)) = accepted else { return };
                let handle = handle.clone();
                let dest = dest.clone();
                conns.spawn(async move {
                    let Ok(chan) =
                        handle.channel_open_custom("chisel", dest.as_bytes()).await
                    else {
                        return;
                    };
                    pipe(chan.into_stream(), conn).await;
                });
            }
            Some(_) = conns.join_next() => {}
        }
    }
}

/// Copy both ways until either side finishes (Go's `cio.Pipe`).
pub async fn pipe(mut channel: impl AsyncRead + AsyncWrite + Unpin, mut tcp: TcpStream) {
    let _ = tokio::io::copy_bidirectional(&mut channel, &mut tcp).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use chisel_core::remote::decode_remote;

    #[tokio::test]
    async fn binding_an_occupied_address_is_an_error() {
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = taken.local_addr().unwrap().port();
        let remote = decode_remote(&format!("R:127.0.0.1:{port}:127.0.0.1:1")).unwrap();
        assert!(listen(&remote).await.is_err());
    }
}
