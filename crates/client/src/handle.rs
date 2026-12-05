//! The embedding API's client handle (decision 0004), a port of Go's `client.Client`
//! (`client/client.go:74-330`).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chisel_core::duration::{env_duration, parse_duration};
use chisel_core::extensions::{Capability, Extensions, Negotiation, require_extended};
use chisel_core::lifecycle::Lifecycle;
use chisel_core::log::{LogSink, Logger};
use chisel_core::remote::{Remote, decode_remote};
use chisel_core::users::parse_auth;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;

use crate::connect::{self, Agreed, Failure, Live};
use crate::proxy::Proxy;
use crate::retry::Retry;
use crate::server_url::{ServerUrl, parse_server_url};
use crate::tls;

/// A client's settings: Go's `client.Config`. `""` means unset, as an empty flag does.
///
/// Unlike the `chisel` binary, the library does not read `$AUTH`; it does read the
/// `CHISEL_*` tuning variables, as Go's library does.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Config {
    /// The chisel server: a URL, or `host:port` (http is assumed).
    pub server: String,
    /// Remotes such as `3000`, `3000:google.com:80`, `R:2222:localhost:22`, `socks`.
    pub remotes: Vec<String>,
    /// The server's expected SHA256 fingerprint. Empty: accept any host key.
    pub fingerprint: String,
    /// `<user>:<pass>` credentials.
    pub auth: String,
    /// SSH keepalive interval; zero disables it.
    pub keepalive: Duration,
    /// Retries before giving up; `None` retries forever.
    pub max_retry_count: Option<u32>,
    /// The first wait before reconnecting; doubles per attempt.
    pub min_retry_interval: Duration,
    /// The longest wait before reconnecting.
    pub max_retry_interval: Duration,
    /// An HTTP CONNECT or SOCKS5 proxy URL to reach the server through.
    pub proxy: String,
    /// Headers sent with the WebSocket upgrade, in order (Go `Headers`). A `Host` header
    /// replaces the server URL's host.
    pub headers: Vec<(String, String)>,
    /// TLS settings for `https://` and `wss://` servers.
    pub tls: TlsConfig,
    /// Debug lines, for this client only (Go `c.Debug`).
    pub verbose: bool,
    /// Where this client's log lines go. `None`: Go's stamped `client: …` lines on stderr.
    pub log: Option<LogSink>,
    /// chisel-rs extension mode (decision 0005): offer or accept extensions beyond Go chisel,
    /// negotiated with the peer. `false` (the default) is plain Go chisel, byte for byte.
    pub extended: bool,
    /// A pinned domain for extensions' wire names, `<name>@<domain>` (decision 0005 §4).
    /// Needs `extended`. Empty: use the server's.
    pub extension_domain: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            server: String::new(),
            remotes: Vec::new(),
            fingerprint: String::new(),
            auth: String::new(),
            keepalive: Duration::from_secs(25),
            max_retry_count: None,
            min_retry_interval: Duration::from_secs(1),
            max_retry_interval: Duration::from_secs(300),
            proxy: String::new(),
            headers: Vec::new(),
            tls: TlsConfig::default(),
            verbose: false,
            log: None,
            extended: false,
            extension_domain: String::new(),
        }
    }
}

/// A client's TLS settings (Go `client.TLSConfig`).
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct TlsConfig {
    /// Accept any server certificate.
    pub skip_verify: bool,
    /// PEM CA bundle to verify the server with, instead of the system roots.
    pub ca: String,
    /// PEM client certificate (mutual TLS); needs `key`.
    pub cert: String,
    /// PEM client private key (mutual TLS); needs `cert`.
    pub key: String,
    /// The TLS server name (SNI). Empty: the server URL's host.
    pub server_name: String,
}

/// Why a client could not be built, started or kept running. `Display` is the line the
/// `chisel` binary prints.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// A remote is invalid, or its local port cannot be bound.
    Remote(String),
    /// The server URL is invalid.
    ServerUrl(String),
    /// The proxy URL is invalid.
    Proxy(String),
    /// `auth` is not `<user>:<pass>`.
    Auth(String),
    /// The TLS settings are invalid or their files unreadable.
    Tls(String),
    /// A local listener could not be bound when starting.
    Listen(std::io::Error),
    /// The connection attempts ran out.
    Connection(String),
    /// [`Client::start`] was called on a client that is already started.
    AlreadyStarted,
    /// [`Client::wait`] was called before [`Client::start`].
    NotStarted,
    /// An extension setting is invalid, or set without `extended` (decision 0005).
    Extension(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Remote(m)
            | Error::ServerUrl(m)
            | Error::Proxy(m)
            | Error::Auth(m)
            | Error::Tls(m)
            | Error::Connection(m)
            | Error::Extension(m) => f.write_str(m),
            Error::Listen(e) => e.fmt(f),
            Error::AlreadyStarted => f.write_str("already started"),
            Error::NotStarted => f.write_str("not started yet"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Listen(e) => Some(e),
            _ => None,
        }
    }
}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Listen(m) => Error::Listen(std::io::Error::other(m)),
            Failure::GaveUp => Error::Connection(Failure::GaveUp.to_string()),
        }
    }
}

/// The extensions this client implements (decision 0005 §4). Each extension adds its
/// [`Capability`] here, subject to its own settings. None yet.
fn capabilities() -> Vec<Capability> {
    Vec::new()
}

/// The extension settings of `config` that are set, by field name: each needs `extended`
/// (decision 0005 §7). Each extension adds its own, as the binary's `extension_flags` does.
fn extension_settings(config: &Config) -> Vec<&'static str> {
    let mut set = Vec::new();
    if !config.extension_domain.is_empty() {
        set.push("extension_domain");
    }
    set
}

/// What `new` resolves and every session reuses.
struct Prepared {
    server: ServerUrl,
    remotes: Vec<Remote>,
    auth: String,
    fingerprint: String,
    tls: Option<Arc<rustls::ClientConfig>>,
    headers: Vec<(String, String)>,
    server_name: String,
    proxy: Option<Proxy>,
    keepalive: Duration,
    retry: Retry,
    log: Logger,
    /// The live SSH connection, watched by [`Client::ready`].
    live: Live,
    /// What this client offers; `None` without `extended`.
    extensions: Option<Negotiation>,
    /// The current connection's agreed extensions, for [`Client::extensions`].
    agreed: Agreed,
}

/// A chisel client (Go `client.Client`). Needs a tokio runtime from [`Client::start`] on.
/// Dropping it stops it at once.
pub struct Client {
    prepared: Arc<Prepared>,
    lifecycle: Lifecycle<Failure>,
    running: Mutex<Option<Running>>,
}

struct Running {
    task: JoinHandle<()>,
    stop: Option<oneshot::Sender<()>>,
}

impl Client {
    /// Check the settings and load the TLS files (Go `NewClient`), in Go's order. Binds no
    /// port, though it checks that each local port is free.
    pub fn new(config: Config) -> Result<Client, Error> {
        let remotes = validate_remotes(&config.remotes).map_err(Error::Remote)?;
        let server = parse_server_url(&config.server).map_err(Error::ServerUrl)?;
        let proxy = non_empty(&config.proxy)
            .map(Proxy::parse)
            .transpose()
            .map_err(Error::Proxy)?;
        if non_empty(&config.auth).is_some_and(|a| parse_auth(a).0.is_empty()) {
            return Err(Error::Auth(
                "invalid auth string, expected <user>:<pass>".into(),
            ));
        }
        require_extended(config.extended, &extension_settings(&config), "extended")
            .map_err(Error::Extension)?;
        let extensions =
            Negotiation::from_config(config.extended, &config.extension_domain, capabilities())
                .map_err(Error::Extension)?;
        let log = Logger::new("client", config.verbose, config.log.clone());
        let tls = server
            .tls
            .then(|| {
                tls::client_config(
                    tls::TlsOptions {
                        skip_verify: config.tls.skip_verify,
                        ca: non_empty(&config.tls.ca),
                        cert: non_empty(&config.tls.cert),
                        key: non_empty(&config.tls.key),
                    },
                    &log,
                )
            })
            .transpose()
            .map_err(Error::Tls)?;
        let max_count = config.max_retry_count.map_or(-1, i64::from);
        let retry = Retry::new(
            max_count,
            config.min_retry_interval,
            config.max_retry_interval,
            &log,
        );
        Ok(Client {
            prepared: Arc::new(Prepared {
                server,
                remotes,
                auth: config.auth,
                fingerprint: config.fingerprint,
                tls,
                headers: config.headers,
                server_name: config.tls.server_name,
                proxy,
                keepalive: config.keepalive,
                retry,
                log,
                live: watch::Sender::new(None),
                extensions,
                agreed: Agreed::default(),
            }),
            lifecycle: Lifecycle::default(),
            running: Mutex::new(None),
        })
    }

    /// Bind the local listeners and keep a connection to the server in the background,
    /// reconnecting per the retry settings (Go `Start`).
    pub async fn start(&self) -> Result<(), Error> {
        if !self.lifecycle.begin() {
            return Err(Error::AlreadyStarted);
        }
        let (stop, stopped) = oneshot::channel();
        let prepared = self.prepared.clone();
        let finisher = self.lifecycle.finisher();
        let task = tokio::spawn(async move {
            let p = &*prepared;
            let env = |k: &str| std::env::var(k).ok();
            let opts = connect::Options {
                log: &p.log,
                auth: non_empty(&p.auth),
                fingerprint: &p.fingerprint,
                tls: p.tls.as_ref(),
                headers: &p.headers,
                server_name: non_empty(&p.server_name),
                proxy: p.proxy.as_ref(),
                ssh_wait: env_duration(&env, "SSH_WAIT", Duration::from_secs(35)),
                dial_timeout: env_duration(&env, "DIAL_TIMEOUT", Duration::from_secs(30)),
                keepalive: p.keepalive,
                ping_timeout: env("CHISEL_PING_TIMEOUT").and_then(|v| parse_duration(&v).ok()),
                ws_buff_size: env("CHISEL_WS_BUFF_SIZE")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0),
                ws_timeout: Some(env_duration(&env, "WS_TIMEOUT", Duration::from_secs(45))),
                extensions: p.extensions.as_ref(),
                agreed: Some(&p.agreed),
            };
            let shutdown = async {
                let _ = stopped.await;
            };
            let result = connect::run(
                p.server.clone(),
                p.remotes.clone(),
                opts,
                p.retry,
                &p.live,
                shutdown,
            )
            .await;
            finisher.finish(result);
        });
        *self.lock() = Some(Running {
            task,
            stop: Some(stop),
        });
        Ok(())
    }

    /// Wait for a live connection to the server (Go `Ready`): `true` once connected, `false`
    /// if the client stops first. Wrap it in `tokio::time::timeout` for a deadline.
    pub async fn ready(&self) -> bool {
        let mut live = self.prepared.live.subscribe();
        tokio::select! {
            biased;
            () = self.lifecycle.ended() => false,
            up = live.wait_for(Option::is_some) => up.is_ok(),
        }
    }

    /// The extensions agreed with the server for the current connection (decision 0005 §7):
    /// `None` while not connected; empty in compatible mode, which is always the case
    /// without [`Config::extended`].
    pub fn extensions(&self) -> Option<Extensions> {
        self.prepared
            .agreed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Wait until the client stops (Go `Wait`). [`Client::close`] is `Ok`; running out of
    /// retries is [`Error::Connection`]. Several tasks may wait at once.
    pub async fn wait(&self) -> Result<(), Error> {
        match self.lifecycle.wait().await {
            None => Err(Error::NotStarted),
            Some(result) => result.map_err(Error::from),
        }
    }

    /// [`Client::start`], then [`Client::wait`] (Go `Run`).
    pub async fn run(&self) -> Result<(), Error> {
        self.start().await?;
        self.wait().await
    }

    /// Stop the client (Go `Close`): drop the connection and the local listeners, and log
    /// `Cancelled`. [`Client::wait`] then returns `Ok`.
    pub fn close(&self) {
        if let Some(stop) = self.lock().as_mut().and_then(|r| r.stop.take()) {
            let _ = stop.send(());
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Running>> {
        self.running.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("server", &self.prepared.server.to_url())
            .finish_non_exhaustive()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some(running) = self.lock().as_ref() {
            running.task.abort();
        }
    }
}

/// A setting that is not empty (Go treats an empty flag value as unset).
fn non_empty(v: &str) -> Option<&str> {
    Some(v).filter(|v| !v.is_empty())
}

/// Go `NewClient`'s remote validation (client/client.go:154-174), in Go's order.
fn validate_remotes(specs: &[String]) -> Result<Vec<Remote>, String> {
    let remotes = specs
        .iter()
        .map(|s| decode_remote(s).map_err(|e| format!("Failed to decode remote '{s}': {e}")))
        .collect::<Result<Vec<_>, _>>()?;
    if remotes.iter().filter(|r| r.stdio).count() > 1 {
        return Err("Only one stdio is allowed".into());
    }
    // Confirm every non-reverse TCP listener can bind before connecting.
    if let Some(r) = remotes.iter().find(|r| {
        !r.reverse && !r.stdio && r.local_proto == "tcp" && !chisel_tunnel::listen::can_listen(r)
    }) {
        return Err(format!("Client cannot listen on {r}"));
    }
    Ok(remotes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `udpsocks` is a real remote now (B-096/B-106), no longer "not implemented yet".
    #[test]
    fn udpsocks_remotes_are_accepted() {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let spec = format!("127.0.0.1:{port}:udpsocks");
        let remotes = validate_remotes(&[spec]).expect("udpsocks must validate");
        assert!(remotes[0].udpsocks);
    }
}
