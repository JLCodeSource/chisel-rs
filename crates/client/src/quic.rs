//! The client's QUIC data path (decision 0008, amendment 1): ask for the endpoint over the
//! SSH session, connect with the pinned certificate and the token, and say where it stands.
//! Once attached, the connection is published through the [`Link`] and new tunnels use it
//! (decision 0008 §5); while it is not, or when it fails, they use SSH channels. The server's
//! streams and flows (reverse remotes) are served here for as long as it is attached.

use std::sync::Arc;
use std::time::Duration;

use chisel_core::extensions::Extensions;
use chisel_core::log::Logger;
use chisel_core::quic::{CAPABILITY, ENDPOINT, Endpoint, SERVES_STREAMS};
use chisel_core::vpn::wire_name;
use russh::GlobalRequestReply;
use russh::client::Handle;

use crate::connect::Handler;
use crate::log::info;
use crate::reverse::{Exit, serve_quic};

/// How long the QUIC handshake and attach may take before the websocket path is used (0008 §6).
pub(crate) const DEADLINE: Duration = Duration::from_secs(3);

/// Where the QUIC path stands.
#[derive(Clone, Debug)]
pub(crate) enum State {
    /// Asked for and not yet answered.
    Pending,
    /// Not in use: not asked for, refused, unreachable, or lost.
    Down,
    /// Attached: new tunnels use it (decision 0008 §5).
    Up(chisel_tunnel::quic::Path),
}

impl State {
    pub(crate) fn path(&self) -> Option<chisel_tunnel::quic::Path> {
        match self {
            State::Up(path) => Some(path.clone()),
            State::Pending | State::Down => None,
        }
    }
}

/// Publishes the path's [`State`] to the tunnels.
pub(crate) type Link = tokio::sync::watch::Sender<State>;

/// Closes the QUIC connection and takes it out of the link when the session's task ends.
struct CloseOnDrop<'a>(chisel_tunnel::quic::Connection, Option<&'a Link>);

impl Drop for CloseOnDrop<'_> {
    fn drop(&mut self) {
        if let Some(link) = self.1 {
            link.send_replace(State::Down);
        }
        self.0.close(0u32.into(), b"session ended");
    }
}

/// Runs for the life of a session that agreed `quic`: asks for the endpoint, connects in the
/// background, and logs the outcome. Everything else keeps using the websocket path.
pub(crate) async fn run(
    session: Arc<Handle<Handler>>,
    agreed: Extensions,
    host: String,
    require_pq: bool,
    log: Logger,
    link: Option<Link>,
    exit: Exit,
) {
    let Some(domain) = agreed.version(CAPABILITY.name).and(agreed.domain()) else {
        return;
    };
    let unavailable = |why: String| {
        if let Some(link) = &link {
            link.send_replace(State::Down);
        }
        info!(log, "QUIC unavailable ({why}): using the websocket path");
    };
    let reply = match session
        .global_request(wire_name(ENDPOINT, domain), SERVES_STREAMS)
        .await
    {
        Ok(GlobalRequestReply::Success(payload)) => payload,
        Ok(GlobalRequestReply::Failure(why)) => {
            return unavailable(format!(
                "the server refused: {}",
                String::from_utf8_lossy(&why)
            ));
        }
        Err(e) => return unavailable(e.to_string()),
    };
    let endpoint = match Endpoint::decode(&reply) {
        Ok(endpoint) => endpoint,
        Err(e) => return unavailable(e),
    };
    let target = endpoint.resolve(&host);
    let attach = async {
        let token = endpoint.token_bytes()?;
        let addr = tokio::net::lookup_host(&target)
            .await
            .map_err(|e| format!("{target}: {e}"))?
            .next()
            .ok_or_else(|| format!("{target}: no address"))?;
        chisel_tunnel::quic::connect(addr, &endpoint.cert_sha256, &token, require_pq).await
    };
    let conn = match tokio::time::timeout(DEADLINE, attach).await {
        Ok(Ok(conn)) => conn,
        Ok(Err(why)) => return unavailable(why),
        Err(_) => return unavailable(format!("timeout after {}s", DEADLINE.as_secs())),
    };
    let conn = CloseOnDrop(conn, link.as_ref());
    let path = chisel_tunnel::quic::Path::new(conn.0.clone());
    if let Some(link) = &link {
        link.send_replace(State::Up(path.clone()));
    }
    info!(log, "QUIC data path: connected to {target}");
    path.serve(|incoming| {
        tokio::spawn(serve_quic(exit.clone(), incoming));
    })
    .await;
    let lost = conn.0.closed().await;
    info!(
        log,
        "QUIC data path: lost ({lost}), using the websocket path"
    );
}
