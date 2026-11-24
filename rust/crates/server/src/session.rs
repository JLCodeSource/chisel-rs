//! One client connection: WebSocket upgrade, SSH server, `config` handshake, `chisel` channels.

use std::sync::Arc;

use chisel_core::BUILD_VERSION;
use chisel_core::remote::l4_proto;
use chisel_core::users::User;

use chisel_core::keys::PrivateKey;
use russh::server::{self, Auth, GlobalRequestReply, Handler, Msg, Session};
use russh::{Channel, ChannelOpenFailure};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;

use crate::handshake::{channel_allowed, check_config, versions_differ};
use crate::log::info;
use crate::reverse::{bind_reverse, can_listen, pipe};
use crate::users::Users;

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
        let options = options.clone();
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
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// `--reverse`: clients may ask the server to listen (`R:` remotes).
    pub reverse: bool,
    /// Who may connect; empty means everybody.
    pub users: Arc<Users>,
}

async fn connection(
    config: Arc<server::Config>,
    tcp: TcpStream,
    options: Options,
) -> Result<(), String> {
    let peer = tcp.peer_addr().map(|a| a.to_string()).unwrap_or_default();
    let ws = chisel_tunnel::ws_accept(tcp)
        .await
        .map_err(|e| e.to_string())?;
    let running = server::run_stream(
        config,
        ws,
        ChiselHandler {
            options,
            peer,
            user: None,
            tasks: JoinSet::new(),
        },
    )
    .await
    .map_err(|e| e.to_string())?;
    running.await.map_err(|e| e.to_string())
}

struct ChiselHandler {
    options: Options,
    /// The client's address, for log lines.
    peer: String,
    /// The authenticated user; `None` when authentication is off.
    user: Option<User>,
    /// Everything this session spawned (reverse listeners, tunnelled
    /// connections). Dropping the handler drops the set, which aborts them all.
    tasks: JoinSet<()>,
}

impl ChiselHandler {
    /// Run `task` for the lifetime of this session, reaping finished ones.
    fn spawn(&mut self, task: impl Future<Output = ()> + Send + 'static) {
        while self.tasks.try_join_next().is_some() {}
        self.tasks.spawn(task);
    }

    /// The `config` request: validate it, start the reverse listeners, reply.
    fn handle_config(&mut self, payload: &[u8], session: &Session) -> GlobalRequestReply {
        let cfg = match check_config(
            payload,
            self.user.as_ref(),
            self.options.reverse,
            &can_listen,
        ) {
            Ok(cfg) => cfg,
            Err(msg) => return GlobalRequestReply::Failure(msg.into_bytes()),
        };
        if versions_differ(&cfg.version, BUILD_VERSION) {
            info!(
                "session: Client version ({}) differs from server version ({})",
                cfg.version.strip_prefix('v').unwrap_or(&cfg.version),
                BUILD_VERSION.strip_prefix('v').unwrap_or(BUILD_VERSION),
            );
        }
        for remote in cfg.remotes.into_iter().filter(|r| r.reverse) {
            self.spawn(bind_reverse(session.handle(), remote));
        }
        GlobalRequestReply::Success(Vec::new())
    }
}

impl Handler for ChiselHandler {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        let users = &self.options.users;
        if users.is_empty() {
            return Ok(Auth::Accept);
        }
        match users.authenticate(user, password) {
            Some(found) => {
                self.user = Some(found.clone());
                Ok(Auth::Accept)
            }
            None => {
                info!("Login failed for user {user:?} ({})", self.peer);
                Ok(Auth::reject())
            }
        }
    }

    async fn global_request_unknown(
        &mut self,
        name: &str,
        data: &[u8],
        session: &mut Session,
    ) -> Result<GlobalRequestReply, Self::Error> {
        Ok(match name {
            "ping" => GlobalRequestReply::Success(b"pong".to_vec()),
            "config" => self.handle_config(data, session),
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
        if !channel_allowed(self.user.as_ref(), &dest) {
            let (addr, _) = l4_proto(&dest);
            info!("Denied connection to {addr} (ACL)");
            reply
                .reject(ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        }
        match TcpStream::connect(&dest).await {
            Ok(dst) => {
                reply.accept().await;
                self.spawn(pipe(channel.into_stream(), dst));
            }
            Err(_) => reply.reject(ChannelOpenFailure::ConnectFailed).await,
        }
        Ok(())
    }
}
