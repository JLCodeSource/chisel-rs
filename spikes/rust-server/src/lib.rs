//! Throwaway spike (crs-7lg.3): can a russh server accept the stock Go chisel client?
use std::sync::Arc;

use russh::keys::{Algorithm, PrivateKey};
use russh::server::{self, Auth, GlobalRequestReply, Handler, Msg, Session};
use russh::{Channel, ChannelOpenFailure};
use tokio::net::{TcpListener, TcpStream};

mod ws;

/// Like [`serve`] but only accepts the given user/password.
pub async fn serve_with_auth(listener: TcpListener, user: &str, pass: &str) -> anyhow::Result<()> {
    run(
        listener,
        Some((user.to_string(), pass.to_string())),
        Arc::default(),
    )
    .await
}

/// Serve chisel (WS upgrade with `chisel-v3` -> SSH server) on `listener` forever.
pub async fn serve(listener: TcpListener) -> anyhow::Result<()> {
    run(listener, None, Arc::default()).await
}

/// Like [`serve`] but records what the server saw in `stats`.
pub async fn serve_with_stats(listener: TcpListener, stats: Arc<Stats>) -> anyhow::Result<()> {
    run(listener, None, stats).await
}

/// Counters the tests use to observe the server side of the protocol.
#[derive(Default)]
pub struct Stats {
    /// `ping` global requests answered with `pong`.
    pub pings: std::sync::atomic::AtomicUsize,
}

type Creds = Option<(String, String)>;

async fn run(listener: TcpListener, creds: Creds, stats: Arc<Stats>) -> anyhow::Result<()> {
    let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
    let config = Arc::new(server::Config {
        server_id: russh::SshId::Standard("SSH-chisel-v3-server".into()),
        keys: vec![key],
        auth_rejection_time: std::time::Duration::from_millis(10),
        ..Default::default()
    });
    loop {
        let (tcp, _) = listener.accept().await?;
        let config = config.clone();
        let creds = creds.clone();
        let stats = stats.clone();
        tokio::spawn(async move {
            if let Err(e) = session(config, tcp, creds, stats).await {
                eprintln!("session ended: {e:#}");
            }
        });
    }
}

async fn session(
    config: Arc<server::Config>,
    tcp: TcpStream,
    creds: Creds,
    stats: Arc<Stats>,
) -> anyhow::Result<()> {
    let stream = ws::accept(tcp).await?;
    let running = server::run_stream(config, stream, ChiselHandler { creds, stats }).await?;
    running.await?;
    Ok(())
}

struct ChiselHandler {
    creds: Creds,
    stats: Arc<Stats>,
}

impl Handler for ChiselHandler {
    type Error = anyhow::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        let ok = match &self.creds {
            None => true,
            Some((u, p)) => u == user && p == password,
        };
        Ok(if ok { Auth::Accept } else { Auth::reject() })
    }

    /// chisel's `config` handshake (server_handler.go:105-148) and `ping` (tunnel_out_ssh.go:21).
    async fn global_request_unknown(
        &mut self,
        name: &str,
        data: &[u8],
        _session: &mut Session,
    ) -> Result<GlobalRequestReply, Self::Error> {
        Ok(match name {
            "ping" => {
                self.stats
                    .pings
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                GlobalRequestReply::Success(b"pong".to_vec())
            }
            "config" => match check_config(data) {
                Ok(()) => GlobalRequestReply::Success(Vec::new()),
                Err(msg) => GlobalRequestReply::Failure(msg.into_bytes()),
            },
            _ => GlobalRequestReply::Failure(Vec::new()),
        })
    }

    async fn channel_open_unknown(
        &mut self,
        channel: Channel<Msg>,
        typ: &str,
        data: &[u8],
        reply: russh::server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        if typ != "chisel" {
            reply.reject(ChannelOpenFailure::UnknownChannelType).await;
            return Ok(());
        }
        // The chisel channel's extra data is the raw destination "host:port".
        let dest = String::from_utf8_lossy(data).to_string();
        match TcpStream::connect(&dest).await {
            Ok(mut dst) => {
                reply.accept().await;
                tokio::spawn(async move {
                    let mut ch = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut ch, &mut dst).await;
                });
            }
            Err(_) => reply.reject(ChannelOpenFailure::ConnectFailed).await,
        }
        Ok(())
    }
}

/// Validate the client's `config` JSON like Go's server does; reverse is never enabled here.
fn check_config(data: &[u8]) -> Result<(), String> {
    let cfg: serde_json::Value =
        serde_json::from_slice(data).map_err(|_| "invalid config".to_string())?;
    let reverse = cfg["Remotes"]
        .as_array()
        .is_some_and(|r| r.iter().any(|r| r["Reverse"].as_bool() == Some(true)));
    if reverse {
        return Err("Reverse port forwarding not enabled on server".into());
    }
    Ok(())
}
