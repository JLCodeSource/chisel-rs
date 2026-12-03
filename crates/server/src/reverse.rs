//! Reverse remotes (`R:`): the server listens, the client dials.

use chisel_core::remote::Remote;
use chisel_tunnel::udp::Limits;
use russh::Disconnect;
use russh::server;
use std::sync::Arc;

use crate::log::{debug, info};
use chisel_core::log::Logger;
use chisel_tunnel::stats::{Unopened, pipe_remote};
use tokio::net::TcpListener;
use tokio::task::JoinSet;

/// Go's `Remote.CanListen` for TCP: can the local address be bound right now?
pub fn can_listen(remote: &Remote) -> bool {
    match remote.local_proto.as_str() {
        "tcp" => chisel_tunnel::listen::can_listen_tcp(&remote.local()),
        "udp" => chisel_tunnel::listen::can_listen_udp(&remote.local()),
        _ => false,
    }
}

/// Bind the local side of a reverse remote.
pub async fn listen(remote: &Remote) -> std::io::Result<TcpListener> {
    chisel_tunnel::listen::tcp(&remote.local()).await
}

/// Listen for a reverse remote and tunnel each connection to the client over a
/// server-opened `chisel` channel whose extra data is the destination
/// (`tunnel_in_proxy.go:174`). Runs until the task is aborted; a bind failure
/// closes the session, as in Go (`server_handler.go:160-175`). `prefix` is the line prefix of
/// the session's tunnel (`session#N: tun`).
pub async fn bind_reverse(log: Logger, handle: server::Handle, remote: Remote, prefix: String) {
    if remote.local_proto == "udp" {
        bind_reverse_udp(log, handle, remote).await;
        return;
    }
    let listener = match listen(&remote).await {
        Ok(listener) => listener,
        Err(e) => {
            info!(
                log,
                "session: reverse listen on {} failed: {e}",
                remote.local()
            );
            let _ = handle
                .disconnect(Disconnect::ByApplication, e.to_string(), String::new())
                .await;
            return;
        }
    };
    let name = format!("{prefix}: proxy#{remote}");
    if remote.udpsocks {
        info!(log, "{name}: Listening");
        serve_udpsocks(log, handle, listener, name).await;
        return;
    }
    info!(log, "{name}: Listening");
    let dest = remote.remote();
    let mut count = 0;
    // Dropped (aborting every tunnelled connection) when this task is aborted.
    let mut conns = JoinSet::new();
    loop {
        tokio::select! {
            accepted = chisel_tunnel::tcp::accept(&listener) => {
                let Ok(conn) = accepted else { return };
                let handle = handle.clone();
                let dest = dest.clone();
                count += 1;
                let name = format!("{name}: conn#{count}");
                let log = log.clone();
                conns.spawn(async move {
                    let open = async {
                        handle
                            .channel_open_custom("chisel", dest.as_bytes())
                            .await
                            .map(|chan| chan.into_stream())
                            .map_err(|e| Unopened::Refused(chisel_tunnel::open_error_text(&e)))
                    };
                    pipe_remote(
                        conn,
                        open,
                        |line| debug!(log, "{name}: {line}"),
                        |line| info!(log, "{name}: {line}"),
                    )
                    .await;
                });
            }
            Some(_) = conns.join_next() => {}
        }
    }
}

/// A reverse `udpsocks` remote: SOCKS5 on the TCP listener and `UDP ASSOCIATE` relayed on a UDP
/// socket bound to the same port; the client is the exit (Go `newSocksProxy`). A UDP bind failure
/// keeps TCP SOCKS available.
async fn serve_udpsocks(log: Logger, handle: server::Handle, listener: TcpListener, name: String) {
    let lines: chisel_tunnel::Log = Arc::new(move |line| info!(log, "{name}: {line}"));
    chisel_tunnel::serve_udpsocks(listener, lines, move |dest| {
        let handle = handle.clone();
        async move {
            let chan = handle
                .channel_open_custom("chisel", dest.as_bytes())
                .await
                .map_err(chisel_tunnel::OpenFailure::from)?;
            Ok(chan.into_stream())
        }
    })
    .await;
}

/// The UDP flavour: datagrams for the local socket go through one `chisel` channel to the client
/// (`dest/udp`), which talks to the target. A bind failure closes the session like TCP.
async fn bind_reverse_udp(log: Logger, handle: server::Handle, remote: Remote) {
    let socket = match chisel_tunnel::listen::udp(&remote.local()).await {
        Ok(s) => s,
        Err(e) => {
            info!(
                log,
                "session: reverse listen on {} failed: {e}",
                remote.local()
            );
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
