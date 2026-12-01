//! Reverse remotes (`R:`): the server listens, the client dials.

use chisel_core::remote::Remote;
use chisel_tunnel::udp::Limits;
use russh::server;
use russh::{ChannelOpenFailure, Disconnect};

use crate::log::info;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;

/// Go's `Remote.CanListen` for TCP: can the local address be bound right now?
pub fn can_listen(remote: &Remote) -> bool {
    match remote.local_proto.as_str() {
        "tcp" => std::net::TcpListener::bind(remote.local()).is_ok(),
        "udp" => std::net::UdpSocket::bind(remote.local()).is_ok(),
        _ => false,
    }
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
    if remote.local_proto == "udp" {
        bind_reverse_udp(handle, remote).await;
        return;
    }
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
    if remote.udpsocks {
        serve_udpsocks(handle, listener, &remote).await;
        return;
    }
    let dest = remote.remote();
    // Dropped (aborting every tunnelled connection) when this task is aborted.
    let mut conns = JoinSet::new();
    loop {
        tokio::select! {
            accepted = chisel_tunnel::tcp::accept(&listener) => {
                let Ok(conn) = accepted else { return };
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

/// A reverse `udpsocks` remote: SOCKS5 on the TCP listener and `UDP ASSOCIATE` relayed on a UDP
/// socket bound to the same port; the client is the exit (Go `newSocksProxy`). A UDP bind failure
/// keeps TCP SOCKS available.
async fn serve_udpsocks(handle: server::Handle, listener: TcpListener, remote: &Remote) {
    let udp = match listener.local_addr() {
        Ok(addr) => match tokio::net::UdpSocket::bind(addr).await {
            Ok(s) => Some(s),
            Err(e) => {
                info!("session: SOCKS UDP unavailable on {addr}: {e} (TCP remains available)");
                None
            }
        },
        Err(_) => None,
    };
    let limits = chisel_tunnel::socks_udp_limits(&|k| std::env::var(k).ok());
    let result = chisel_tunnel::serve_socks_proxy(listener, udp, limits, move |dest| {
        let handle = handle.clone();
        async move {
            let chan = handle
                .channel_open_custom("chisel", dest.as_bytes())
                .await
                .map_err(open_failure)?;
            Ok(chan.into_stream())
        }
    })
    .await;
    if let Err(e) = result {
        info!("session: SOCKS UDP read error on {}: {e}", remote.local());
    }
}

/// Go's `ssh.OpenChannelError` reasons, as the SOCKS entry distinguishes them.
fn open_failure(e: russh::Error) -> chisel_tunnel::OpenFailure {
    match e {
        russh::Error::ChannelOpenFailure(ChannelOpenFailure::AdministrativelyProhibited) => {
            chisel_tunnel::OpenFailure::Prohibited
        }
        russh::Error::ChannelOpenFailure(ChannelOpenFailure::ConnectFailed) => {
            chisel_tunnel::OpenFailure::ConnectionFailed
        }
        _ => chisel_tunnel::OpenFailure::Other,
    }
}

/// The UDP flavour: datagrams for the local socket go through one `chisel` channel to the client
/// (`dest/udp`), which talks to the target. A bind failure closes the session like TCP.
async fn bind_reverse_udp(handle: server::Handle, remote: Remote) {
    let socket = match tokio::net::UdpSocket::bind(remote.local()).await {
        Ok(s) => s,
        Err(e) => {
            info!("session: reverse listen on {} failed: {e}", remote.local());
            let _ = handle
                .disconnect(Disconnect::ByApplication, e.to_string(), String::new())
                .await;
            return;
        }
    };
    let dest = format!("{}/udp", remote.remote());
    let limits = Limits::from_env(&|k| std::env::var(k).ok());
    let _ = chisel_tunnel::udp::listen(socket, limits, || async {
        let chan = handle
            .channel_open_custom("chisel", dest.as_bytes())
            .await
            .map_err(std::io::Error::other)?;
        Ok(chan.into_stream())
    })
    .await;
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
