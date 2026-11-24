//! One client session: WebSocket, SSH, `config` handshake, then local listeners.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use chisel_core::BUILD_VERSION;
use chisel_core::keys::{FingerprintMatch, fingerprint_sha256, verify_fingerprint};
use chisel_core::log::Level;
use chisel_core::remote::Remote;
use chisel_core::users::parse_auth;
use chisel_tunnel::ws_connect;
use russh::GlobalRequestReply;
use russh::client::{self, Handle};
use russh::keys::PublicKeyOrCertificate;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinSet;

use crate::config::encode_config;
use crate::server_url::ServerUrl;

/// Logs like Go's `cio.Logger`: `<date> client: <msg>` on stderr.
fn info(msg: &str) {
    chisel_core::log::emit(Level::Info, "client", format_args!("{msg}"));
}

/// Debug-level line, printed only with `-v`.
fn debug(msg: &str) {
    chisel_core::log::emit(Level::Debug, "client", format_args!("{msg}"));
}

/// Why the host key was refused, shared with the caller since russh only reports "unknown key".
type Rejection = Arc<Mutex<Option<String>>>;

struct Handler {
    fingerprint: String,
    rejection: Rejection,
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
        FingerprintMatch::Sha256 => info(&format!("Fingerprint {}", fingerprint_sha256(blob))),
        FingerprintMatch::LegacyMd5 { sha256 } => info(&format!(
            "Specified deprecated MD5 fingerprint ({expect}), please update to the new SHA256 fingerprint: {sha256}"
        )),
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
}

/// Connects and serves the forward remotes, giving up once the SSH connection ends.
pub async fn run(
    server: ServerUrl,
    remotes: Vec<Remote>,
    opts: Options<'_>,
    shutdown: impl Future<Output = ()>,
) -> Result<(), String> {
    // Go's connectionLoop retries with backoff after a disconnect (crs-05d.5); that loop wraps
    // `run_session`. With no retries left it gives up. A shutdown, even mid-connect, ends the
    // client cleanly, and dropping `run_session` drops its listeners and the SSH session.
    tokio::select! {
        result = run_session(&server, &remotes, opts) => {
            result?;
            info("Disconnected");
            info("Give up");
            Err("connection attempts exhausted".into())
        }
        () = shutdown => {
            info("Cancelled");
            Ok(())
        }
    }
}

/// One session: connect, handshake, serve the listeners, and return when the SSH connection
/// ends. Errors are failures to establish the session. The listeners die with the session.
async fn run_session(
    server: &ServerUrl,
    remotes: &[Remote],
    opts: Options<'_>,
) -> Result<(), String> {
    info(&format!("Connecting to {}", server.to_url()));
    let (session, closed) = connect_session(server, opts).await?;
    let session = Arc::new(session);
    let t0 = Instant::now();
    debug("Sending config");
    send_config(&session, remotes).await?;
    info(&format!("Connected (Latency {:?})", t0.elapsed()));
    let mut listeners = JoinSet::new();
    for remote in remotes.iter().filter(|r| !r.reverse) {
        let listener = TcpListener::bind(remote.local())
            .await
            .map_err(|e| e.to_string())?;
        info(&format!("tun: proxy#{remote}: Listening"));
        listeners.spawn(serve_remote(session.clone(), listener, remote.remote()));
    }
    // Resolves (as an error) when russh drops the handler, however the session ended.
    let _ = closed.await;
    Ok(())
}

/// WebSocket upgrade, SSH handshake and password auth with the `--auth` credentials.
async fn connect_session(
    server: &ServerUrl,
    opts: Options<'_>,
) -> Result<(Handle<Handler>, oneshot::Receiver<()>), String> {
    let ws = ws_connect(&server.host_port, &server.path, &[])
        .await
        .map_err(|e| e.to_string())?;
    debug("Handshaking...");
    let rejection = Rejection::default();
    let (closed_tx, closed) = oneshot::channel();
    let handler = Handler {
        fingerprint: opts.fingerprint.to_string(),
        rejection: rejection.clone(),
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
        info("Authentication failed");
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

/// Accepts local connections and tunnels each through a `chisel` channel.
async fn serve_remote(session: Arc<Handle<Handler>>, listener: TcpListener, dest: String) {
    loop {
        let Ok((mut conn, _)) = listener.accept().await else {
            continue;
        };
        let session = session.clone();
        let dest = dest.clone();
        tokio::spawn(async move {
            match session.channel_open_custom("chisel", dest.as_bytes()).await {
                Ok(chan) => {
                    let mut chan = chan.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut conn, &mut chan).await;
                }
                Err(e) => info(&format!("Stream error: {e}")),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            run(server, Vec::new(), opts, async {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }),
        )
        .await
        .expect("client ignored the shutdown");
        assert_eq!(result, Ok(()));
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
