//! One client connection: WebSocket upgrade, SSH server, `config` handshake, `chisel` channels.

use std::sync::Arc;

use chisel_core::keys::PrivateKey;
use russh::server::{self, Auth, GlobalRequestReply, Handler, Msg, Session};
use russh::{Channel, ChannelOpenFailure};
use tokio::net::{TcpListener, TcpStream};

use crate::handshake::check_config;
use crate::reverse::{bind_reverse, can_listen, pipe};

/// Accept connections on `listener` forever.
pub async fn serve(
    listener: TcpListener,
    key: &PrivateKey,
    options: Options,
) -> Result<(), String> {
    let config = Arc::new(ssh_config(key)?);
    loop {
        let (tcp, _) = listener.accept().await.map_err(|e| e.to_string())?;
        let config = config.clone();
        tokio::spawn(async move {
            let _ = connection(config, tcp, options).await;
        });
    }
}

/// The SSH server settings: chisel's banner and the chisel host key.
fn ssh_config(key: &PrivateKey) -> Result<server::Config, String> {
    let host_key = russh::keys::decode_secret_key(&key.pem(), None).map_err(|e| e.to_string())?;
    Ok(server::Config {
        server_id: russh::SshId::Standard(
            format!("SSH-{}-server", chisel_tunnel::PROTOCOL_VERSION).into(),
        ),
        keys: vec![host_key],
        auth_rejection_time: std::time::Duration::from_millis(10),
        ..Default::default()
    })
}

/// Server-wide switches that shape every session.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// `--reverse`: clients may ask the server to listen (`R:` remotes).
    pub reverse: bool,
}

async fn connection(
    config: Arc<server::Config>,
    tcp: TcpStream,
    options: Options,
) -> Result<(), String> {
    let ws = chisel_tunnel::ws_accept(tcp)
        .await
        .map_err(|e| e.to_string())?;
    let running = server::run_stream(config, ws, ChiselHandler { options })
        .await
        .map_err(|e| e.to_string())?;
    running.await.map_err(|e| e.to_string())
}

struct ChiselHandler {
    options: Options,
}

impl Handler for ChiselHandler {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, _password: &str) -> Result<Auth, Self::Error> {
        Ok(Auth::Accept)
    }

    async fn global_request_unknown(
        &mut self,
        name: &str,
        data: &[u8],
        session: &mut Session,
    ) -> Result<GlobalRequestReply, Self::Error> {
        Ok(match name {
            "ping" => GlobalRequestReply::Success(b"pong".to_vec()),
            "config" => match check_config(data, None, self.options.reverse, &can_listen) {
                Ok(cfg) => {
                    for remote in cfg.remotes.into_iter().filter(|r| r.reverse) {
                        tokio::spawn(bind_reverse(session.handle(), remote));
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
        // The channel's extra data is the raw destination "host:port".
        let dest = String::from_utf8_lossy(data).into_owned();
        match TcpStream::connect(&dest).await {
            Ok(dst) => {
                reply.accept().await;
                tokio::spawn(pipe(channel.into_stream(), dst));
            }
            Err(_) => reply.reject(ChannelOpenFailure::ConnectFailed).await,
        }
        Ok(())
    }
}
