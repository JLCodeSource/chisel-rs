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
        false,
    )
    .await
}

/// Serve chisel (WS upgrade with `chisel-v3` -> SSH server) on `listener` forever.
pub async fn serve(listener: TcpListener) -> anyhow::Result<()> {
    run(listener, None, Arc::default(), false).await
}

/// Like [`serve`] but reverse remotes (`R:...`) are allowed: the server listens
/// and tunnels each connection back to the client over a server-opened `chisel` channel.
pub async fn serve_reverse(listener: TcpListener) -> anyhow::Result<()> {
    run(listener, None, Arc::default(), true).await
}

/// Like [`serve`] but records what the server saw in `stats`.
pub async fn serve_with_stats(listener: TcpListener, stats: Arc<Stats>) -> anyhow::Result<()> {
    run(listener, None, stats, false).await
}

/// Counters the tests use to observe the server side of the protocol.
#[derive(Default)]
pub struct Stats {
    /// `ping` global requests answered with `pong`.
    pub pings: std::sync::atomic::AtomicUsize,
}

type Creds = Option<(String, String)>;

async fn run(
    listener: TcpListener,
    creds: Creds,
    stats: Arc<Stats>,
    reverse: bool,
) -> anyhow::Result<()> {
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
            if let Err(e) = session(config, tcp, creds, stats, reverse).await {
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
    reverse: bool,
) -> anyhow::Result<()> {
    let stream = ws::accept(tcp).await?;
    let running = server::run_stream(
        config,
        stream,
        ChiselHandler {
            creds,
            stats,
            reverse,
        },
    )
    .await?;
    running.await?;
    Ok(())
}

struct ChiselHandler {
    creds: Creds,
    stats: Arc<Stats>,
    reverse: bool,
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
        session: &mut Session,
    ) -> Result<GlobalRequestReply, Self::Error> {
        Ok(match name {
            "ping" => {
                self.stats
                    .pings
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                GlobalRequestReply::Success(b"pong".to_vec())
            }
            "config" => match check_config(data, self.reverse) {
                Ok(remotes) => {
                    for r in remotes {
                        tokio::spawn(bind_reverse(session.handle(), r));
                    }
                    GlobalRequestReply::Success(Vec::new())
                }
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

/// A reverse remote: the server listens on `listen` and the client dials `dest`.
struct ReverseRemote {
    listen: String,
    dest: String,
}

/// Validate the client's `config` JSON like Go's server does (server_handler.go:105-148);
/// returns the reverse remotes to bind.
fn check_config(data: &[u8], allow_reverse: bool) -> Result<Vec<ReverseRemote>, String> {
    let cfg: serde_json::Value =
        serde_json::from_slice(data).map_err(|_| "invalid config".to_string())?;
    let mut out = Vec::new();
    for r in cfg["Remotes"].as_array().into_iter().flatten() {
        if r["Reverse"].as_bool() != Some(true) {
            continue;
        }
        if !allow_reverse {
            return Err("Reverse port forwarding not enabled on server".into());
        }
        let s = |k: &str| r[k].as_str().unwrap_or("").to_string();
        out.push(ReverseRemote {
            listen: format!("{}:{}", s("LocalHost"), s("LocalPort")),
            dest: format!("{}:{}", s("RemoteHost"), s("RemotePort")),
        });
    }
    Ok(out)
}

/// Listen for a reverse remote and tunnel each connection to the client over a
/// server-opened `chisel` channel whose extra data is the destination
/// (tunnel_in_proxy.go:174).
async fn bind_reverse(handle: server::Handle, r: ReverseRemote) {
    let Ok(listener) = TcpListener::bind(&r.listen).await else {
        return;
    };
    while let Ok((mut conn, _)) = listener.accept().await {
        let handle = handle.clone();
        let dest = r.dest.clone();
        tokio::spawn(async move {
            let Ok(chan) = handle.channel_open_custom("chisel", dest.as_bytes()).await else {
                return;
            };
            let mut chan = chan.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut conn, &mut chan).await;
        });
    }
}
