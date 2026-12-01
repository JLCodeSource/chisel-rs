//! One client session: WebSocket, SSH, `config` handshake, then local listeners.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chisel_core::BUILD_VERSION;
use chisel_core::keys::{FingerprintMatch, fingerprint_sha256, verify_fingerprint};
use chisel_core::remote::Remote;
use chisel_core::users::parse_auth;
use chisel_tunnel::{ws_upgrade, ws_upgrade_tls};
use russh::client::{self, ChannelOpenHandle, Handle, Msg};
use russh::keys::PublicKeyOrCertificate;
use russh::{Channel, ChannelOpenFailure, GlobalRequestReply};
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::oneshot;
use tokio::task::JoinSet;

use crate::config::encode_config;
use crate::log::{debug, info};
use crate::proxy::Proxy;
use crate::retry::{Backoff, Retry, exhausted};
use crate::reverse;
use crate::server_url::ServerUrl;
use chisel_core::duration::format_duration;

/// Why the host key was refused, shared with the caller since russh only reports "unknown key".
type Rejection = Arc<Mutex<Option<String>>>;

struct Handler {
    fingerprint: String,
    rejection: Rejection,
    /// Go's `Config.Outbound`: only a client with `R:` remotes dials targets for the server.
    outbound: bool,
    /// Go's `Config.Socks`: serve SOCKS5 on `socks` channels, only with `R:` and a socks remote.
    socks: bool,
    /// Dropped with the handler, i.e. when russh's session task ends, however it ends.
    _closed: oneshot::Sender<()>,
}

impl client::Handler for Handler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let blob = host_key_blob(key).map_err(|_| russh::Error::UnknownKey)?;
        match verify_fingerprint(&self.fingerprint, &blob) {
            Ok(matched) => {
                log_match(&self.fingerprint, &blob, &matched);
                Ok(true)
            }
            Err(msg) => {
                *self.rejection.lock().unwrap() = Some(msg);
                Ok(false)
            }
        }
    }

    /// A reverse tunnel connection: the server opens a `chisel` channel whose extra data is the
    /// target, and we dial it (Go `handleSSHChannel`, `tunnel_out_ssh.go`).
    async fn server_channel_open_custom(
        &mut self,
        channel: Channel<Msg>,
        _typ: &str,
        data: &[u8],
        reply: ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        if !self.outbound {
            debug!("Denied outbound connection");
            reply
                .reject(ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        }
        let target = String::from_utf8_lossy(data).into_owned();
        if target == chisel_tunnel::SOCKS_DESTINATION {
            if self.socks {
                reply.accept().await;
                tokio::spawn(async move {
                    let _ = chisel_tunnel::serve_socks(channel.into_stream()).await;
                });
            } else {
                debug!("Denied socks request, please enable socks");
                reply
                    .reject(ChannelOpenFailure::AdministrativelyProhibited)
                    .await;
            }
            return Ok(());
        }
        if target == chisel_tunnel::SOCKS_UDP_DESTINATION {
            if self.socks {
                reply.accept().await;
                let limits = chisel_tunnel::socks_udp_limits(&|k| std::env::var(k).ok());
                tokio::spawn(async move {
                    let _ = chisel_tunnel::serve_socks_udp(channel.into_stream(), limits).await;
                });
            } else {
                debug!("Denied socks request, please enable socks");
                reply
                    .reject(ChannelOpenFailure::AdministrativelyProhibited)
                    .await;
            }
            return Ok(());
        }
        tokio::spawn(reverse::serve(channel, reply, target));
        Ok(())
    }
}

/// The SSH wire-format blob Go's `ssh.PublicKey.Marshal` would hash.
fn host_key_blob(key: &PublicKeyOrCertificate) -> Result<Vec<u8>, russh::keys::ssh_key::Error> {
    match key {
        PublicKeyOrCertificate::PublicKey { key, .. } => key.to_bytes(),
        PublicKeyOrCertificate::Certificate(cert) => cert.to_bytes(),
    }
}

/// Go's log lines for an accepted fingerprint.
fn log_match(expect: &str, blob: &[u8], matched: &FingerprintMatch) {
    match matched {
        FingerprintMatch::Unchecked => {}
        FingerprintMatch::Sha256 => info!("Fingerprint {}", fingerprint_sha256(blob)),
        FingerprintMatch::LegacyMd5 { sha256 } => info!(
            "Specified deprecated MD5 fingerprint ({expect}), please update to the new SHA256 fingerprint: {sha256}"
        ),
    }
}

/// The `--auth` / `$AUTH` credentials as (user, password); empty when unset or without a colon.
pub fn credentials(auth: Option<&str>) -> (String, String) {
    parse_auth(auth.unwrap_or_default())
}

/// How the client identifies itself and checks the server.
#[derive(Debug, Default, Clone, Copy)]
pub struct Options<'a> {
    /// `--auth` / `$AUTH` as `user:pass`.
    pub auth: Option<&'a str>,
    /// `--fingerprint`; empty accepts any host key.
    pub fingerprint: &'a str,
    /// The handshake settings for `wss://` servers.
    pub tls: Option<&'a Arc<rustls::ClientConfig>>,
    /// `--header` values sent on the WebSocket upgrade request.
    pub headers: &'a [(String, String)],
    /// TLS server name from `--sni` / `--hostname`; defaults to the server's host.
    pub server_name: Option<&'a str>,
    /// `--proxy`: where to tunnel the connection to the server through.
    pub proxy: Option<&'a Proxy>,
    /// `$CHISEL_WS_TIMEOUT`: bounds dial + TLS + WebSocket upgrade (Go `HandshakeTimeout`).
    /// `None` leaves the handshake unbounded.
    pub ws_timeout: Option<Duration>,
    /// `--keepalive`: how often to ping the server; zero disables pings.
    pub keepalive: Duration,
    /// `$CHISEL_PING_TIMEOUT`: how long a ping may stay unanswered; the keepalive interval when unset.
    pub ping_timeout: Option<Duration>,
}

/// A session that ran for at least this long resets the backoff (Go: `connected`).
const STABLE_AFTER: Duration = Duration::from_secs(5);

/// How one session ended.
struct SessionEnd {
    /// It stayed up long enough to count as a successful connection.
    stable: bool,
    /// Why it could not be established; `None` for a disconnect after connecting.
    error: Option<String>,
}

/// Go's `connectionLoop`: runs sessions, retrying with backoff until the retries run out. A
/// shutdown, even mid-connect or mid-backoff, ends the client cleanly, and dropping the loop
/// drops the session's listeners and SSH connection.
pub async fn run(
    server: ServerUrl,
    remotes: Vec<Remote>,
    opts: Options<'_>,
    retry: Retry,
    shutdown: impl Future<Output = ()>,
) -> Result<(), String> {
    tokio::select! {
        result = retry_loop(&server, &remotes, opts, retry) => result,
        () = shutdown => {
            info!("Cancelled");
            Ok(())
        }
    }
}

async fn retry_loop(
    server: &ServerUrl,
    remotes: &[Remote],
    opts: Options<'_>,
    retry: Retry,
) -> Result<(), String> {
    let mut backoff = Backoff::new(retry.min_interval, retry.max_interval);
    loop {
        let end = run_session(server, remotes, opts).await;
        if end.stable {
            backoff.reset();
        }
        let attempt = backoff.attempt();
        if let Some(err) = &end.error {
            if attempt > 0 {
                info!(
                    "Connection error: {err} (Attempt: {attempt}/{})",
                    retry.max_label()
                );
            } else {
                info!("Connection error: {err}");
            }
        }
        if exhausted(attempt, retry.max_count) {
            info!("Give up");
            return Err("connection attempts exhausted".into());
        }
        let delay = backoff.next_delay();
        info!("Retrying in {}...", format_duration(delay));
        tokio::time::sleep(delay).await;
    }
}

/// One session: connect, handshake, serve the listeners, and return when the SSH connection
/// ends. The listeners die with the session.
async fn run_session(server: &ServerUrl, remotes: &[Remote], opts: Options<'_>) -> SessionEnd {
    match opts.proxy {
        Some(p) => info!("Connecting to {} via {}", server.to_url(), p.raw),
        None => info!("Connecting to {}", server.to_url()),
    }
    let fail = |error: String| SessionEnd {
        stable: false,
        error: Some(error),
    };
    let (session, closed) = match connect_session(server, opts, Serves::of(remotes)).await {
        Ok(s) => s,
        Err(e) => return fail(e),
    };
    let session = Arc::new(session);
    let t0 = Instant::now();
    debug!("Sending config");
    if let Err(e) = send_config(&session, remotes).await {
        return fail(e);
    }
    info!("Connected (Latency {:?})", t0.elapsed());
    let mut listeners = JoinSet::new();
    if !opts.keepalive.is_zero() {
        let timeout = opts.ping_timeout.unwrap_or(opts.keepalive);
        listeners.spawn(keep_alive(session.clone(), opts.keepalive, timeout));
    }
    for remote in remotes.iter().filter(|r| !r.reverse) {
        if remote.stdio {
            info!("tun: proxy#{remote}: Listening");
            listeners.spawn(serve_stdio(session.clone(), remote.remote()));
            continue;
        }
        if remote.local_proto == "udp" {
            let socket = match UdpSocket::bind(remote.local()).await {
                Ok(s) => s,
                Err(e) => return fail(format!("listen: {e}")),
            };
            info!("tun: proxy#{remote}: Listening");
            listeners.spawn(serve_udp(session.clone(), socket, remote.remote()));
            continue;
        }
        let listener = match TcpListener::bind(remote.local()).await {
            Ok(l) => l,
            Err(e) => return fail(listen_error(&remote.local(), &e)),
        };
        info!("tun: proxy#{remote}: Listening");
        if remote.udpsocks {
            listeners.spawn(serve_udpsocks(
                session.clone(),
                listener,
                remote.to_string(),
            ));
            continue;
        }
        listeners.spawn(serve_remote(session.clone(), listener, remote.remote()));
    }
    // Resolves (as an error) when russh drops the handler, however the session ended.
    let _ = closed.await;
    info!("Disconnected");
    SessionEnd {
        stable: t0.elapsed() > STABLE_AFTER,
        error: None,
    }
}

/// Go's `keepAliveLoop`: ping the server, and close the connection on the first failed ping.
async fn keep_alive(session: Arc<Handle<Handler>>, interval: Duration, timeout: Duration) {
    let ping = || async {
        chisel_core::keepalive::check_pong(
            session
                .global_request("ping", b"")
                .await
                .map(|(GlobalRequestReply::Success(p) | GlobalRequestReply::Failure(p))| p),
        )
    };
    let why = chisel_core::keepalive::run(interval, timeout, ping).await;
    debug!("ping failed: {why}");
    let _ = session
        .disconnect(russh::Disconnect::ByApplication, "", "en")
        .await;
}

/// Go's `net.Listen` error text, e.g. `listen tcp 0.0.0.0:80: bind: address already in use`.
fn listen_error(addr: &str, e: &std::io::Error) -> String {
    let reason = match e.kind() {
        std::io::ErrorKind::AddrInUse => "address already in use".to_string(),
        std::io::ErrorKind::PermissionDenied => "permission denied".to_string(),
        _ => e.to_string(),
    };
    format!("listen tcp {addr}: bind: {reason}")
}

/// WebSocket upgrade, SSH handshake and password auth with the `--auth` credentials.
async fn connect_session(
    server: &ServerUrl,
    opts: Options<'_>,
    serves: Serves,
) -> Result<(Handle<Handler>, oneshot::Receiver<()>), String> {
    match opts.tls {
        Some(config) => {
            let ws = within(opts.ws_timeout, async {
                let tcp = Proxy::dial(opts.proxy, &server.host_port)
                    .await
                    .map_err(|e| e.to_string())?;
                let name =
                    ServerName::try_from(opts.server_name.unwrap_or(server.host()).to_string())
                        .map_err(|e| e.to_string())?;
                ws_upgrade_tls(
                    tcp,
                    &server.host_port,
                    name,
                    config.clone(),
                    &server.path,
                    opts.headers,
                )
                .await
                .map_err(|e| e.to_string())
            })
            .await?;
            ssh_session(ws, opts, serves).await
        }
        None => {
            let ws = within(opts.ws_timeout, async {
                let tcp = Proxy::dial(opts.proxy, &server.host_port)
                    .await
                    .map_err(|e| e.to_string())?;
                ws_upgrade(tcp, &server.host_port, &server.path, opts.headers)
                    .await
                    .map_err(|e| e.to_string())
            })
            .await?;
            ssh_session(ws, opts, serves).await
        }
    }
}

/// Go's `Dialer.HandshakeTimeout`: fails with Go's "i/o timeout" when `limit` passes first.
async fn within<T>(
    limit: Option<Duration>,
    fut: impl Future<Output = Result<T, String>>,
) -> Result<T, String> {
    match limit {
        Some(d) => tokio::time::timeout(d, fut)
            .await
            .unwrap_or_else(|_| Err("i/o timeout".into())),
        None => fut.await,
    }
}

/// What the server may ask this client to do (Go's `Config.Outbound` and `Config.Socks`).
#[derive(Clone, Copy)]
struct Serves {
    outbound: bool,
    socks: bool,
}

impl Serves {
    fn of(remotes: &[Remote]) -> Self {
        let outbound = remotes.iter().any(|r| r.reverse);
        Serves {
            outbound,
            socks: outbound && remotes.iter().any(|r| r.socks),
        }
    }
}

/// SSH handshake and password auth, with the `--auth` credentials, over an upgraded WebSocket.
async fn ssh_session<S>(
    ws: S,
    opts: Options<'_>,
    serves: Serves,
) -> Result<(Handle<Handler>, oneshot::Receiver<()>), String>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    debug!("Handshaking...");
    let rejection = Rejection::default();
    let (closed_tx, closed) = oneshot::channel();
    let handler = Handler {
        fingerprint: opts.fingerprint.to_string(),
        rejection: rejection.clone(),
        outbound: serves.outbound,
        socks: serves.socks,
        _closed: closed_tx,
    };
    let mut session = client::connect_stream(Arc::new(client::Config::default()), ws, handler)
        .await
        .map_err(|e| {
            rejection
                .lock()
                .unwrap()
                .take()
                .unwrap_or_else(|| e.to_string())
        })?;
    let (user, pass) = credentials(opts.auth);
    let result = session
        .authenticate_password(user, pass)
        .await
        .map_err(|e| e.to_string())?;
    if !result.success() {
        info!("Authentication failed");
        return Err("unable to authenticate".into());
    }
    Ok((session, closed))
}

/// The chisel `config` handshake; the server's refusal text becomes the error.
async fn send_config(session: &Handle<Handler>, remotes: &[Remote]) -> Result<(), String> {
    let cfg = encode_config(BUILD_VERSION, remotes);
    match session
        .global_request("config", cfg.as_bytes())
        .await
        .map_err(|e| e.to_string())?
    {
        GlobalRequestReply::Success(_) => Ok(()),
        GlobalRequestReply::Failure(msg) => Err(String::from_utf8_lossy(&msg).into_owned()),
    }
}

/// A `stdio:` remote: this process's stdin/stdout are the one local connection (Go `runStdio`).
async fn serve_stdio(session: Arc<Handle<Handler>>, dest: String) {
    let stdio = tokio::io::join(tokio::io::stdin(), tokio::io::stdout());
    pipe_through_channel(&session, &dest, stdio).await;
}

/// Forwards local datagrams through a `chisel` channel whose destination is `dest/udp`.
async fn serve_udp(session: Arc<Handle<Handler>>, socket: UdpSocket, dest: String) {
    let limits = chisel_tunnel::udp::Limits::from_env(&|k| std::env::var(k).ok());
    let dest = format!("{dest}/udp");
    let result = chisel_tunnel::udp::listen(socket, limits, || async {
        let chan = session
            .channel_open_custom("chisel", dest.as_bytes())
            .await
            .map_err(std::io::Error::other)?;
        Ok(chan.into_stream())
    })
    .await;
    if let Err(e) = result {
        debug!("tun: udp listener stopped: {e}");
    }
}

/// A `udpsocks` remote: SOCKS5 on the TCP listener, with `UDP ASSOCIATE` relayed on a UDP socket
/// bound to the same port (Go `newSocksProxy`, `socks_proxy.go:37-54`). A UDP bind failure keeps
/// TCP SOCKS available.
async fn serve_udpsocks(session: Arc<Handle<Handler>>, listener: TcpListener, name: String) {
    let udp = match listener.local_addr() {
        Ok(addr) => match UdpSocket::bind(addr).await {
            Ok(s) => {
                info!("tun: proxy#{name}: Listening for SOCKS UDP on {addr}");
                Some(s)
            }
            Err(e) => {
                info!(
                    "tun: proxy#{name}: SOCKS UDP unavailable on {addr}: {e} (TCP remains available)"
                );
                None
            }
        },
        Err(_) => None,
    };
    let limits = chisel_tunnel::socks_udp_limits(&|k| std::env::var(k).ok());
    let result = chisel_tunnel::serve_socks_proxy(listener, udp, limits, move |dest| {
        let session = session.clone();
        async move {
            let chan = session
                .channel_open_custom("chisel", dest.as_bytes())
                .await
                .map_err(open_failure)?;
            Ok(chan.into_stream())
        }
    })
    .await;
    if let Err(e) = result {
        info!("tun: proxy#{name}: SOCKS UDP read error: {e}");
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

/// Accepts local connections and tunnels each through a `chisel` channel.
async fn serve_remote(session: Arc<Handle<Handler>>, listener: TcpListener, dest: String) {
    loop {
        let Ok(conn) = chisel_tunnel::tcp::accept(&listener).await else {
            continue;
        };
        let session = session.clone();
        let dest = dest.clone();
        tokio::spawn(async move { pipe_through_channel(&session, &dest, conn).await });
    }
}

/// Open a `chisel` channel to `dest` and copy both ways until either side closes.
async fn pipe_through_channel(
    session: &Handle<Handler>,
    dest: &str,
    mut local: impl AsyncRead + AsyncWrite + Unpin,
) {
    match session.channel_open_custom("chisel", dest.as_bytes()).await {
        Ok(chan) => {
            let _ = tokio::io::copy_bidirectional(&mut local, &mut chan.into_stream()).await;
        }
        Err(e) => info!("Stream error: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNLIMITED: Retry = Retry {
        max_count: -1,
        min_interval: Duration::from_millis(10),
        max_interval: Duration::from_millis(20),
    };

    /// With the server gone every attempt fails; unlimited retries keep going until shutdown.
    #[tokio::test]
    async fn unlimited_retries_run_until_shutdown() {
        let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = closed.local_addr().unwrap().to_string();
        drop(closed);
        let server = crate::server_url::parse_server_url(&addr).unwrap();
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            run(server, Vec::new(), Options::default(), UNLIMITED, async {
                tokio::time::sleep(Duration::from_millis(300)).await;
            }),
        )
        .await
        .expect("retry loop ignored the shutdown");
        assert_eq!(result, Ok(()));
    }

    /// With N retries the client makes N+1 attempts, then gives up with an error.
    #[tokio::test]
    async fn gives_up_after_max_retry_count() {
        let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = closed.local_addr().unwrap().to_string();
        drop(closed);
        let server = crate::server_url::parse_server_url(&addr).unwrap();
        let retry = Retry {
            max_count: 2,
            ..UNLIMITED
        };
        let result = run(
            server,
            Vec::new(),
            Options::default(),
            retry,
            std::future::pending(),
        )
        .await;
        assert_eq!(result, Err("connection attempts exhausted".into()));
    }

    /// Go logs "Cancelled" and returns nil when its context is cancelled, even mid-connect:
    /// a server that never answers the upgrade must not hold the client up.
    #[tokio::test]
    async fn shutdown_while_connecting_is_a_clean_exit() {
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server =
            crate::server_url::parse_server_url(&silent.local_addr().unwrap().to_string()).unwrap();
        let opts = Options::default();
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            run(server, Vec::new(), opts, UNLIMITED, async {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }),
        )
        .await
        .expect("client ignored the shutdown");
        assert_eq!(result, Ok(()));
    }

    /// Go's `Dialer.HandshakeTimeout`: a server that accepts but never answers the upgrade fails
    /// the attempt once the timeout passes (B-157).
    #[tokio::test]
    async fn stalled_upgrade_fails_after_ws_timeout() {
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server =
            crate::server_url::parse_server_url(&silent.local_addr().unwrap().to_string()).unwrap();
        let opts = Options {
            ws_timeout: Some(Duration::from_millis(200)),
            ..Options::default()
        };
        let serves = Serves::of(&[]);
        let result = tokio::time::timeout(
            Duration::from_secs(3),
            connect_session(&server, opts, serves),
        )
        .await
        .expect("upgrade ignored the WebSocket timeout");
        assert!(result.is_err());
    }

    #[test]
    fn credentials_split_at_the_first_colon() {
        assert_eq!(credentials(Some("foo:bar")), ("foo".into(), "bar".into()));
        assert_eq!(credentials(Some("a:b:c")), ("a".into(), "b:c".into()));
    }

    #[test]
    fn credentials_are_empty_without_auth_or_colon() {
        assert_eq!(credentials(None), (String::new(), String::new()));
        assert_eq!(credentials(Some("nocolon")), (String::new(), String::new()));
    }
}
