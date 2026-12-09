//! The QUIC data path's transport (decision 0008, amendment 1): a self-signed listener whose
//! certificate the peer pins by hash, and the attach stream that ties a QUIC connection to
//! the SSH session whose token it presents. Slice 1: no tunnel data flows yet; every stream
//! after the attach stream and every datagram is refused.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chisel_core::quic::TokenStore;
use tokio::sync::mpsc;

/// What a [`Listener`] is told to do.
#[derive(Debug, Clone, Copy)]
pub struct Settings {
    /// `--require-pq`: only the hybrid post-quantum TLS groups (amendment 1, A2).
    pub require_pq: bool,
    /// How long a connection may take to attach after its handshake (0008 §4).
    pub attach_deadline: Duration,
    /// How long a token stays valid (0008 §3).
    pub token_lifetime: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            require_pq: false,
            attach_deadline: chisel_core::quic::ATTACH_DEADLINE,
            token_lifetime: chisel_core::quic::TOKEN_LIFETIME,
        }
    }
}

/// A QUIC connection tied to an SSH session.
#[derive(Debug)]
pub struct Attached {
    /// The session the token was issued for.
    pub session: u32,
    /// The peer's address.
    pub remote: SocketAddr,
    /// The connection; closing it ends the QUIC path.
    pub conn: quinn::Connection,
}

/// What happened on the listener.
#[derive(Debug)]
pub enum Event {
    /// A connection presented a valid token.
    Attached(Attached),
    /// A connection was refused: a wrong, used or expired token, a bad attach, or no attach in time.
    Refused { remote: SocketAddr, why: String },
}

/// The UDP listener of one server.
pub struct Listener {
    _tokens: Arc<Mutex<TokenStore>>,
}

impl Listener {
    /// Binds `addr` and serves in the background; attaches and refusals come back as events.
    pub fn bind(
        _addr: SocketAddr,
        _settings: Settings,
    ) -> Result<(Listener, mpsc::UnboundedReceiver<Event>), String> {
        unimplemented!()
    }

    /// The bound address.
    pub fn local_addr(&self) -> SocketAddr {
        unimplemented!()
    }

    /// The SHA-256 of the certificate the listener presents, as hex.
    pub fn cert_sha256(&self) -> String {
        unimplemented!()
    }

    /// A fresh single-use token for `session`.
    pub fn issue(&self, _session: u32) -> [u8; chisel_core::quic::TOKEN_LEN] {
        unimplemented!()
    }

    /// Forgets the token `session` still holds, when it ends.
    pub fn forget(&self, _session: u32) {
        unimplemented!()
    }

    /// Stops listening and closes every connection.
    pub fn close(&self) {
        unimplemented!()
    }
}

/// Connects to `addr`, pinning the certificate whose SHA-256 is `cert_sha256`, and attaches
/// with `token`. The connection is ready for the session's data once this returns.
pub async fn connect(
    _addr: SocketAddr,
    _cert_sha256: &str,
    _token: &[u8; chisel_core::quic::TOKEN_LEN],
    _require_pq: bool,
) -> Result<quinn::Connection, String> {
    unimplemented!()
}

/// The handshake alone, with no attach: for tests of what an unattached connection may do.
#[cfg(test)]
async fn handshake(
    _addr: SocketAddr,
    _cert_sha256: &str,
    _provider: Arc<quinn::rustls::crypto::CryptoProvider>,
) -> Result<quinn::Connection, String> {
    unimplemented!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chisel_core::quic::TOKEN_LEN;

    const LOOPBACK: &str = "127.0.0.1:0";

    fn bind(settings: Settings) -> (Listener, mpsc::UnboundedReceiver<Event>) {
        Listener::bind(LOOPBACK.parse().unwrap(), settings).unwrap()
    }

    async fn event(rx: &mut mpsc::UnboundedReceiver<Event>) -> Event {
        tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("an event in time")
            .expect("the listener is open")
    }

    #[tokio::test]
    async fn a_valid_token_attaches_the_connection_to_its_session() {
        let (l, mut rx) = bind(Settings::default());
        let token = l.issue(5);
        let conn = connect(l.local_addr(), &l.cert_sha256(), &token, false)
            .await
            .unwrap();
        match event(&mut rx).await {
            Event::Attached(a) => {
                assert_eq!(a.session, 5);
                assert_eq!(a.remote.ip(), conn.remote_address().ip());
                assert!(a.remote.port() != 0);
            }
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn a_wrong_token_is_refused_and_reported() {
        let (l, mut rx) = bind(Settings::default());
        l.issue(1);
        let err = connect(l.local_addr(), &l.cert_sha256(), &[0; TOKEN_LEN], false)
            .await
            .unwrap_err();
        assert!(err.contains("refused"), "{err}");
        assert!(matches!(event(&mut rx).await, Event::Refused { .. }));
    }

    #[tokio::test]
    async fn a_token_works_once() {
        let (l, mut rx) = bind(Settings::default());
        let token = l.issue(2);
        connect(l.local_addr(), &l.cert_sha256(), &token, false)
            .await
            .unwrap();
        assert!(matches!(event(&mut rx).await, Event::Attached(_)));
        let err = connect(l.local_addr(), &l.cert_sha256(), &token, false)
            .await
            .unwrap_err();
        assert!(err.contains("refused"), "{err}");
        assert!(matches!(event(&mut rx).await, Event::Refused { .. }));
    }

    #[tokio::test]
    async fn an_expired_token_is_refused() {
        let (l, mut rx) = bind(Settings {
            token_lifetime: Duration::from_millis(50),
            ..Settings::default()
        });
        let token = l.issue(3);
        tokio::time::sleep(Duration::from_millis(120)).await;
        let err = connect(l.local_addr(), &l.cert_sha256(), &token, false)
            .await
            .unwrap_err();
        assert!(err.contains("refused"), "{err}");
        assert!(matches!(event(&mut rx).await, Event::Refused { .. }));
    }

    #[tokio::test]
    async fn a_certificate_that_does_not_match_the_pin_fails_the_handshake() {
        let (l, mut rx) = bind(Settings::default());
        let token = l.issue(4);
        let err = connect(l.local_addr(), &"00".repeat(32), &token, false)
            .await
            .unwrap_err();
        assert!(!err.is_empty());
        // The token was never presented, so it still works with the right pin.
        connect(l.local_addr(), &l.cert_sha256(), &token, false)
            .await
            .unwrap();
        assert!(matches!(event(&mut rx).await, Event::Attached(_)));
    }

    #[tokio::test]
    async fn a_connection_that_does_not_attach_in_time_is_closed() {
        let (l, mut rx) = bind(Settings {
            attach_deadline: Duration::from_millis(200),
            ..Settings::default()
        });
        let provider = Arc::new(quinn::rustls::crypto::aws_lc_rs::default_provider());
        let conn = handshake(l.local_addr(), &l.cert_sha256(), provider)
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), conn.closed())
            .await
            .expect("closed by the server");
        match event(&mut rx).await {
            Event::Refused { why, .. } => assert!(why.contains("attach"), "{why}"),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn a_first_stream_that_is_not_an_attach_is_refused() {
        let (l, mut rx) = bind(Settings::default());
        let provider = Arc::new(quinn::rustls::crypto::aws_lc_rs::default_provider());
        let conn = handshake(l.local_addr(), &l.cert_sha256(), provider)
            .await
            .unwrap();
        let (mut send, _recv) = conn.open_bi().await.unwrap();
        let _ = send.write_all(b"GET / HTTP/1.1\r\n\r\n").await;
        let _ = send.finish();
        tokio::time::timeout(Duration::from_secs(5), conn.closed())
            .await
            .expect("closed by the server");
        assert!(matches!(event(&mut rx).await, Event::Refused { .. }));
    }

    #[tokio::test]
    async fn once_attached_further_streams_and_datagrams_are_refused() {
        let (l, mut rx) = bind(Settings::default());
        let token = l.issue(6);
        let conn = connect(l.local_addr(), &l.cert_sha256(), &token, false)
            .await
            .unwrap();
        assert!(matches!(event(&mut rx).await, Event::Attached(_)));
        let (mut send, mut recv) = conn.open_bi().await.unwrap();
        let _ = send.write_all(b"hello").await;
        let _ = send.finish();
        let read = tokio::time::timeout(Duration::from_secs(5), recv.read_to_end(16))
            .await
            .expect("the server answers");
        assert!(read.is_err(), "the stream is reset, not served: {read:?}");
        assert_eq!(conn.max_datagram_size(), None, "datagrams are off");
    }

    #[tokio::test]
    async fn require_pq_refuses_a_client_without_the_hybrid_groups() {
        let (l, _rx) = bind(Settings {
            require_pq: true,
            ..Settings::default()
        });
        let classical = Arc::new(quinn::rustls::crypto::CryptoProvider {
            kx_groups: vec![quinn::rustls::crypto::aws_lc_rs::kx_group::X25519],
            ..quinn::rustls::crypto::aws_lc_rs::default_provider()
        });
        assert!(
            handshake(l.local_addr(), &l.cert_sha256(), classical)
                .await
                .is_err()
        );
        let token = l.issue(8);
        connect(l.local_addr(), &l.cert_sha256(), &token, true)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_require_pq_client_connects_to_a_default_server() {
        let (l, _rx) = bind(Settings::default());
        let token = l.issue(9);
        connect(l.local_addr(), &l.cert_sha256(), &token, true)
            .await
            .unwrap();
    }
}
