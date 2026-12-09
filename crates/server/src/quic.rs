//! The server's QUIC data path (decision 0008, amendment 1): the UDP listener, the endpoint a
//! session is told about, and the attached connection that ends with its session.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use chisel_core::log::Logger;
use chisel_core::quic::{Endpoint, TOKEN_LIFETIME, encode_token};
use chisel_tunnel::quic::{Attached, Event, Listener, Settings};

use crate::log::{debug, info};

/// One server's QUIC state, shared by its sessions.
pub(crate) struct Quic {
    listener: Listener,
    /// `--quic-advertise`: empty means the host the client used, with the UDP port.
    advertise: String,
    log: Logger,
    /// The sessions that were told the endpoint, with their QUIC connection once attached.
    sessions: Mutex<HashMap<u32, Option<chisel_tunnel::quic::Connection>>>,
}

impl Quic {
    /// Binds the UDP listener and follows its events in the background.
    pub(crate) fn start(
        addr: SocketAddr,
        advertise: String,
        require_pq: bool,
        log: Logger,
    ) -> Result<Arc<Quic>, String> {
        let (listener, mut events) = Listener::bind(
            addr,
            Settings {
                require_pq,
                ..Settings::default()
            },
        )?;
        let quic = Arc::new(Quic {
            listener,
            advertise,
            log,
            sessions: Mutex::default(),
        });
        let follower = quic.clone();
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                follower.event(event);
            }
        });
        Ok(quic)
    }

    pub(crate) fn local_addr(&self) -> SocketAddr {
        self.listener.local_addr()
    }

    fn event(&self, event: Event) {
        match event {
            Event::Attached(Attached {
                session,
                remote,
                conn,
            }) => {
                let mut sessions = self.sessions.lock().unwrap();
                match sessions.get_mut(&session) {
                    Some(slot) => {
                        info!(self.log, "session#{session}: QUIC attached from {remote}");
                        *slot = Some(conn);
                    }
                    // The session ended between the token and the attach.
                    None => conn.close(1u32.into(), b"session ended"),
                }
            }
            Event::Refused { remote, why } => {
                info!(self.log, "QUIC attach refused from {remote}: {why}");
            }
        }
    }

    /// What to tell `session` (0008 §3): a fresh token, the certificate hash, the address.
    pub(crate) fn endpoint(&self, session: u32) -> Endpoint {
        self.sessions.lock().unwrap().insert(session, None);
        let addr = if self.advertise.is_empty() {
            format!(":{}", self.local_addr().port())
        } else {
            self.advertise.clone()
        };
        Endpoint {
            addr,
            cert_sha256: self.listener.cert_sha256(),
            token: encode_token(&self.listener.issue(session)),
            expires: TOKEN_LIFETIME.as_secs(),
        }
    }

    /// `session` has ended: its token is void and its QUIC connection closes.
    pub(crate) fn end(&self, session: u32) {
        self.listener.forget(session);
        if let Some(Some(conn)) = self.sessions.lock().unwrap().remove(&session) {
            conn.close(0u32.into(), b"session ended");
            debug!(
                self.log,
                "session#{session}: QUIC path closed with the session"
            );
        }
    }

    /// Stops listening; attached connections close with the endpoint.
    pub(crate) fn close(&self) {
        self.listener.close();
    }
}

/// Held by a session that asked for the endpoint: its end ends the QUIC path with it.
pub(crate) struct QuicSession {
    quic: Arc<Quic>,
    id: u32,
}

impl QuicSession {
    pub(crate) fn new(quic: Arc<Quic>, id: u32) -> QuicSession {
        QuicSession { quic, id }
    }
}

impl Drop for QuicSession {
    fn drop(&mut self) {
        self.quic.end(self.id);
    }
}
