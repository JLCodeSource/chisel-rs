//! One client session: WebSocket, SSH, `config` handshake, then local listeners.

use std::sync::Arc;
use std::time::Instant;

use chisel_core::BUILD_VERSION;
use chisel_core::remote::Remote;
use chisel_core::users::parse_auth;
use chisel_tunnel::ws_connect;
use russh::GlobalRequestReply;
use russh::client::{self, Handle};
use tokio::net::TcpListener;

use crate::config::encode_config;
use crate::server_url::ServerUrl;

/// Logs like Go's `cio.Logger`: `<date> client: <msg>` on stderr.
fn info(msg: &str) {
    eprintln!("client: {msg}");
}

struct Handler;

impl client::Handler for Handler {
    type Error = russh::Error;

    // Fingerprint verification lands with the auth/fingerprint bead (crs-b9u.7).
    async fn check_server_key(
        &mut self,
        _key: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

/// The `--auth` / `$AUTH` credentials as (user, password); empty when unset or without a colon.
pub fn credentials(auth: Option<&str>) -> (String, String) {
    parse_auth(auth.unwrap_or_default())
}

/// Connects, handshakes and serves the forward remotes until the process ends.
pub async fn run(
    server: ServerUrl,
    remotes: Vec<Remote>,
    auth: Option<&str>,
) -> Result<(), String> {
    info(&format!("Connecting to {}", server.to_url()));
    let session = Arc::new(connect_session(&server, auth).await?);
    let t0 = Instant::now();
    send_config(&session, &remotes).await?;
    info(&format!("Connected (Latency {:?})", t0.elapsed()));
    for remote in remotes.into_iter().filter(|r| !r.reverse) {
        let listener = TcpListener::bind(remote.local())
            .await
            .map_err(|e| e.to_string())?;
        info(&format!("tun: proxy#{remote}: Listening"));
        tokio::spawn(serve_remote(session.clone(), listener, remote.remote()));
    }
    // Block until the SSH connection ends.
    std::future::pending::<()>().await;
    Ok(())
}

/// WebSocket upgrade, SSH handshake and password auth with the `--auth` credentials.
async fn connect_session(
    server: &ServerUrl,
    auth: Option<&str>,
) -> Result<Handle<Handler>, String> {
    let ws = ws_connect(&server.host_port, &server.path, &[])
        .await
        .map_err(|e| e.to_string())?;
    let mut session = client::connect_stream(Arc::new(client::Config::default()), ws, Handler)
        .await
        .map_err(|e| e.to_string())?;
    let (user, pass) = credentials(auth);
    let result = session
        .authenticate_password(user, pass)
        .await
        .map_err(|e| e.to_string())?;
    if !result.success() {
        info("Authentication failed");
        return Err("unable to authenticate".into());
    }
    Ok(session)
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
