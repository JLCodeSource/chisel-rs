//! The SOCKS5 entry for `udpsocks` remotes (Go `share/tunnel/socks_proxy.go`): one TCP listener
//! and the UDP socket on the same port. TCP clients speak SOCKS5 to this end; `CONNECT` is
//! replayed to the exit over a `socks` channel, `UDP ASSOCIATE` opens a `socks-udp-v1` channel
//! and relays the client's datagrams through it.
//!
//! Associations are told apart by the UDP endpoints actually observed, never by addresses the
//! exit supplies.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use crate::socks_udp::{
    READY, REP_BAD_ADDRESS, REP_DENIED, REP_FAILURE, REP_SUCCESS, REP_UNSUPPORTED, UDP_DESTINATION,
    ip_port, parse_datagram, read_address, read_frame, too_large, write_frame,
};
use crate::udp::Limits;

/// Why the exit refused to open a channel (Go: `ssh.OpenChannelError` reasons).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenKind {
    /// `Prohibited`: SOCKS (or the user) is not allowed on the exit.
    Prohibited,
    /// `ConnectionFailed`: an old exit that does not know the UDP channel name.
    ConnectionFailed,
    Other,
}

/// A refused or impossible channel open: its [`OpenKind`] and, when there was a refusal to
/// report, Go's `OpenChannelError` text (no text: nothing is logged, as with no live tunnel).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFailure {
    pub kind: OpenKind,
    pub text: Option<String>,
}

impl OpenFailure {
    /// There was no tunnel to open a channel on.
    pub fn no_tunnel() -> Self {
        Self {
            kind: OpenKind::Other,
            text: None,
        }
    }
}

impl From<russh::Error> for OpenFailure {
    fn from(e: russh::Error) -> Self {
        // By wire code: the client keeps the peer's description, which makes it an `Other`.
        let kind = match &e {
            russh::Error::ChannelOpenFailure(f) => match f.code() {
                1 => OpenKind::Prohibited,
                2 => OpenKind::ConnectionFailed,
                _ => OpenKind::Other,
            },
            _ => OpenKind::Other,
        };
        Self {
            kind,
            text: Some(open_error_text(&e)),
        }
    }
}

/// Go's `*ssh.OpenChannelError` text: `ssh: rejected: <reason> ("<description>")`.
pub fn open_error_text(e: &russh::Error) -> String {
    let russh::Error::ChannelOpenFailure(failure) = e else {
        return e.to_string();
    };
    let description = match failure {
        russh::ChannelOpenFailure::Other { reason, .. } => reason.as_str(),
        _ => "",
    };
    let reason = match failure.code() {
        1 => "administratively prohibited",
        2 => "connect failed",
        3 => "unknown channel type",
        4 => "resource shortage",
        code => return format!("ssh: rejected: unknown reason {code} ({description:?})"),
    };
    format!("ssh: rejected: {reason} ({description:?})")
}

/// Where the relay reports Go's info-level lines (the caller adds its logger prefix).
pub type Log = Arc<dyn Fn(&str) + Send + Sync>;

/// Datagrams queued per association before the shared listener drops them (Go: `packets`).
const QUEUE: usize = 16;

/// An association's routing state, owned by the shared table.
struct Assoc {
    ip: IpAddr,
    /// The observed UDP endpoint once the first datagram bound it.
    key: Option<(IpAddr, u16)>,
    peer: Option<SocketAddr>,
    tx: mpsc::Sender<Vec<u8>>,
}

#[derive(Default)]
struct Table {
    next: u64,
    assocs: HashMap<u64, Assoc>,
    peers: HashMap<(IpAddr, u16), u64>,
    pending: HashMap<IpAddr, u64>,
}

/// Checks a SOCKS5 username and password (RFC 1929), naming the consumer they belong to.
pub type Authenticator = Arc<dyn Fn(&[u8], &[u8]) -> Option<String> + Send + Sync>;

struct Shared {
    /// `Some`: every connection must log in, and its consumer reaches `open`.
    auth: Option<Authenticator>,
    log: Log,
    limits: Limits,
    udp: Option<Arc<UdpSocket>>,
    table: Mutex<Table>,
}

impl Shared {
    /// Go `register`: refuse over the association cap or when the declared endpoint is taken.
    fn register(&self, ip: IpAddr, port: u16, tx: mpsc::Sender<Vec<u8>>) -> Option<u64> {
        let mut t = self.table.lock().unwrap();
        if t.assocs.len() >= self.limits.max_conns {
            return None;
        }
        let id = t.next;
        let key = (port != 0).then_some((ip, port));
        match key {
            None if t.pending.contains_key(&ip) => return None,
            None => t.pending.insert(ip, id),
            Some(k) if t.peers.contains_key(&k) => return None,
            Some(k) => t.peers.insert(k, id),
        };
        t.next += 1;
        t.assocs.insert(
            id,
            Assoc {
                ip,
                key,
                peer: None,
                tx,
            },
        );
        Some(id)
    }

    fn unregister(&self, id: u64) {
        let mut t = self.table.lock().unwrap();
        let Some(a) = t.assocs.remove(&id) else {
            return;
        };
        if t.pending.get(&a.ip) == Some(&id) {
            t.pending.remove(&a.ip);
        }
        if let Some(k) = a.key
            && t.peers.get(&k) == Some(&id)
        {
            t.peers.remove(&k);
        }
    }

    /// The UDP peer an association's replies go to, once it has sent something.
    fn peer_of(&self, id: u64) -> Option<SocketAddr> {
        self.table.lock().unwrap().assocs.get(&id)?.peer
    }

    /// Go `readUDP`'s routing: queue a datagram on the association that owns `peer`, binding a
    /// pending association to its first observed endpoint.
    fn route(&self, peer: SocketAddr, datagram: &[u8]) {
        let ip = peer.ip().to_canonical();
        let key = (ip, peer.port());
        let mut t = self.table.lock().unwrap();
        let id = match t.peers.get(&key) {
            Some(&id) => id,
            None => {
                let Some(id) = t.pending.remove(&ip) else {
                    return;
                };
                t.peers.insert(key, id);
                if let Some(a) = t.assocs.get_mut(&id) {
                    a.key = Some(key);
                }
                id
            }
        };
        if let Some(a) = t.assocs.get_mut(&id) {
            a.peer.get_or_insert(peer);
            // A stalled association cannot block this shared listener.
            let _ = a.tx.try_send(datagram.to_vec());
        }
    }
}

/// Unregisters the association however its task ends.
struct Registration {
    shared: Arc<Shared>,
    id: u64,
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.shared.unregister(self.id);
    }
}

/// Serve SOCKS5 on `tcp` (and UDP `ASSOCIATE` relays on `udp`, when it could be bound). `open`
/// opens a `chisel` channel to the exit for a destination (`socks` or `socks-udp-v1`). Runs until
/// the listener fails; dropping the future ends every connection.
pub async fn serve<S, F, Fut>(
    tcp: TcpListener,
    udp: Option<UdpSocket>,
    limits: Limits,
    log: Log,
    open: F,
) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    F: Fn(&'static str) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<S, OpenFailure>> + Send + 'static,
{
    serve_with(tcp, udp, limits, log, None, move |destination, _| {
        open(destination)
    })
    .await
}

/// [`serve`] with an optional login: given `auth`, a connection offers username and password
/// (the only method accepted), and `open` learns the consumer it named.
pub async fn serve_with<S, F, Fut>(
    tcp: TcpListener,
    udp: Option<UdpSocket>,
    limits: Limits,
    log: Log,
    auth: Option<Authenticator>,
    open: F,
) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    F: Fn(&'static str, Option<String>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<S, OpenFailure>> + Send + 'static,
{
    let shared = Arc::new(Shared {
        auth,
        log,
        limits,
        udp: udp.map(Arc::new),
        table: Mutex::default(),
    });
    let open = Arc::new(open);
    // Dropped (aborting every connection and association) when this future is.
    let mut conns = JoinSet::new();
    // The extra byte detects oversize datagrams even though the read truncates.
    let mut buf = vec![0u8; limits.max_size + 1];
    loop {
        tokio::select! {
            accepted = tcp.accept() => match accepted {
                Ok((src, _)) => {
                    conns.spawn(handle(shared.clone(), open.clone(), src));
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
            },
            read = recv(shared.udp.as_deref(), &mut buf) => {
                if too_large(&read, limits.max_size) {
                    continue;
                }
                let (n, peer) = read?;
                if parse_datagram(&buf[..n]).is_ok() {
                    shared.route(peer, &buf[..n]);
                }
            }
            Some(_) = conns.join_next() => {}
        }
    }
}

/// A `udpsocks` remote on an already bound TCP listener (Go `newSocksProxy` + `run`): binds the
/// UDP relay beside it (a bind failure keeps TCP SOCKS available), reads the `CHISEL_UDP_*`
/// limits, serves until the listener fails, and reports Go's info lines through `log`. `open` is
/// as for `serve`.
pub async fn serve_udpsocks<S, F, Fut>(tcp: TcpListener, log: Log, open: F)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    F: Fn(&'static str) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<S, OpenFailure>> + Send + 'static,
{
    let udp = match tcp.local_addr() {
        Ok(addr) => match crate::listen::udp(&addr.to_string()).await {
            Ok(s) => {
                log(&format!("Listening for SOCKS UDP on {addr}"));
                Some(s)
            }
            Err(e) => {
                log(&format!(
                    "SOCKS UDP unavailable on {addr}: {e} (TCP remains available)"
                ));
                None
            }
        },
        Err(_) => None,
    };
    let limits = crate::socks_udp::limits_from_env(&|k| std::env::var(k).ok());
    if let Err(e) = serve(tcp, udp, limits, log.clone(), open).await {
        log(&format!("SOCKS UDP read error: {e}"));
    }
}

/// The next datagram on the shared UDP socket; never ready without one.
async fn recv(udp: Option<&UdpSocket>, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
    match udp {
        Some(u) => crate::udp::skip_resets!(u.recv_from(buf)),
        None => std::future::pending().await,
    }
}

/// `VER REP RSV ATYP BND.ADDR BND.PORT`; no address is sent as IPv4 0.0.0.0:0.
async fn reply<W: AsyncWrite + Unpin>(
    w: &mut W,
    code: u8,
    bound: Option<Vec<u8>>,
) -> io::Result<()> {
    let mut out = vec![5, code, 0];
    out.extend(bound.unwrap_or_else(|| vec![1, 0, 0, 0, 0, 0, 0]));
    w.write_all(&out).await
}

fn other(msg: &str) -> io::Error {
    io::Error::other(msg.to_string())
}

/// What the SOCKS handshake and channel setup produced.
enum Setup<S> {
    /// `CONNECT`: the exit's channel, already past its handshake.
    Connect(S),
    /// `UDP ASSOCIATE`: the exit's channel past its [`READY`] marker, and the declared source port.
    Associate(S, u16),
}

async fn handle<S, F, Fut>(shared: Arc<Shared>, open: Arc<F>, mut src: TcpStream) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    F: Fn(&'static str, Option<String>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<S, OpenFailure>> + Send + 'static,
{
    // Bound unfinished handshakes without imposing a control-connection idle timeout.
    let timeout = chisel_core::duration::env_duration(
        &|k| std::env::var(k).ok(),
        "DIAL_TIMEOUT",
        Duration::from_secs(30),
    );
    let setup = tokio::time::timeout(timeout, setup(&shared, &*open, &mut src))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "SOCKS handshake timed out"))??;
    match setup {
        Setup::Connect(mut ch) => {
            crate::stats::copy_both(&mut src, &mut ch).await?;
            Ok(())
        }
        Setup::Associate(ch, port) => associate(shared, src, ch, port).await,
    }
}

/// The SOCKS5 greeting, request and channel opening (Go `handle`, `socks_proxy.go:187-282`).
async fn setup<S, F, Fut>(shared: &Shared, open: &F, src: &mut TcpStream) -> io::Result<Setup<S>>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: Fn(&'static str, Option<String>) -> Fut,
    Fut: Future<Output = Result<S, OpenFailure>>,
{
    let mut greeting = [0u8; 2];
    src.read_exact(&mut greeting).await?;
    if greeting[0] != 5 || greeting[1] == 0 {
        return Err(other("invalid SOCKS greeting"));
    }
    let mut methods = vec![0u8; usize::from(greeting[1])];
    src.read_exact(&mut methods).await?;
    let consumer = match &shared.auth {
        None if methods.contains(&0) => {
            src.write_all(&[5, 0]).await?;
            None
        }
        Some(auth) if methods.contains(&2) => {
            src.write_all(&[5, 2]).await?;
            Some(login(src, auth).await?)
        }
        _ => {
            src.write_all(&[5, 255]).await?;
            return Err(other("no supported SOCKS authentication method"));
        }
    };
    let mut header = [0u8; 3];
    src.read_exact(&mut header).await?;
    if header[0] != 5 || header[2] != 0 {
        reply(src, REP_FAILURE, None).await?;
        return Err(other("invalid SOCKS request"));
    }
    let addr = match read_address(src).await {
        Ok(a) => a,
        Err(e) => {
            let code = if e.kind() == io::ErrorKind::Unsupported {
                REP_BAD_ADDRESS
            } else {
                REP_FAILURE
            };
            reply(src, code, None).await?;
            return Err(e);
        }
    };
    let cmd = header[1];
    if cmd != 1 && cmd != 3 {
        reply(src, REP_UNSUPPORTED, None).await?;
        return Err(other("unsupported SOCKS command"));
    }
    let udp = cmd == 3;
    if udp && shared.udp.is_none() {
        reply(src, REP_FAILURE, None).await?;
        return Err(other("SOCKS UDP unavailable"));
    }
    let mut ch = match open(if udp { UDP_DESTINATION } else { "socks" }, consumer).await {
        Ok(ch) => ch,
        Err(failure) => {
            let code = match failure.kind {
                OpenKind::Prohibited => REP_DENIED,
                OpenKind::ConnectionFailed if udp => REP_UNSUPPORTED,
                _ => REP_FAILURE,
            };
            if let Some(text) = &failure.text {
                (shared.log)(&if udp {
                    format!(
                        "SOCKS UDP channel unavailable: {text} (UDP requires support on both Chisel peers)"
                    )
                } else {
                    format!("SOCKS TCP channel unavailable: {text}")
                });
            }
            reply(src, code, None).await?;
            return Err(other("SOCKS channel unavailable"));
        }
    };
    if !udp {
        // Replay a no-auth greeting on the unchanged legacy TCP SOCKS channel.
        ch.write_all(&[5, 1, 0]).await?;
        let mut answer = [0u8; 2];
        ch.read_exact(&mut answer).await?;
        if answer != [5, 0] {
            return Err(other("unexpected exit SOCKS authentication reply"));
        }
        let mut request = header.to_vec();
        request.extend(&addr.wire);
        ch.write_all(&request).await?;
        return Ok(Setup::Connect(ch));
    }
    // An old exit may accept the channel and then fail its TCP dial; it must never cause a
    // successful UDP reply, so wait for the explicit marker.
    let mut ready = vec![0u8; READY.len()];
    if ch.read_exact(&mut ready).await.is_err() || ready != READY {
        (shared.log)(
            "SOCKS UDP unavailable: exit did not confirm support (upgrade both Chisel peers)",
        );
        reply(src, REP_UNSUPPORTED, None).await?;
        return Err(other("exit did not confirm SOCKS UDP support"));
    }
    Ok(Setup::Associate(ch, addr.port))
}

/// The RFC 1929 sub-negotiation: the consumer the login names, or an error after the failure
/// status.
async fn login(src: &mut TcpStream, auth: &Authenticator) -> io::Result<String> {
    let mut version = [0u8; 2];
    src.read_exact(&mut version).await?;
    let mut user = vec![0u8; usize::from(version[1])];
    src.read_exact(&mut user).await?;
    let mut plen = [0u8; 1];
    src.read_exact(&mut plen).await?;
    let mut pass = vec![0u8; usize::from(plen[0])];
    src.read_exact(&mut pass).await?;
    match auth(&user, &pass).filter(|_| version[0] == 1) {
        Some(consumer) => {
            src.write_all(&[1, 0]).await?;
            Ok(consumer)
        }
        None => {
            src.write_all(&[1, 1]).await?;
            Err(other("SOCKS login refused"))
        }
    }
}

/// Go `associate`: register, reply with the relay endpoint, then pump datagrams until the control
/// connection, the channel or the proxy ends.
async fn associate<S>(shared: Arc<Shared>, mut src: TcpStream, ch: S, port: u16) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (Some(udp), max) = (shared.udp.clone(), shared.limits.max_size) else {
        return Ok(());
    };
    let ip = src.peer_addr()?.ip().to_canonical();
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(QUEUE);
    let Some(id) = shared.register(ip, port, tx) else {
        return reply(&mut src, REP_FAILURE, None).await;
    };
    let _registration = Registration {
        shared: shared.clone(),
        id,
    };
    let bound = ip_port(
        src.local_addr()?.ip().to_canonical(),
        udp.local_addr()?.port(),
    );
    reply(&mut src, REP_SUCCESS, Some(bound)).await?;
    let (mut from_exit, mut to_exit) = tokio::io::split(ch);
    // Every worker ends the association; dropping the set aborts the rest.
    let mut workers = JoinSet::new();
    workers.spawn(async move {
        while let Some(b) = rx.recv().await {
            if write_frame(&mut to_exit, &b, max).await.is_err() {
                break;
            }
        }
    });
    workers.spawn(async move {
        while let Ok(b) = read_frame(&mut from_exit, max).await {
            if parse_datagram(&b).is_err() {
                continue;
            }
            // Never route by the exit's packet address: it is the responder encoded in the
            // SOCKS header, not the local peer.
            if let Some(peer) = shared.peer_of(id) {
                let _ = udp.send_to(&b, peer).await;
            }
        }
    });
    let mut sink = [0u8; 256];
    loop {
        tokio::select! {
            n = src.read(&mut sink) => if !matches!(n, Ok(1..)) { break },
            _ = workers.join_next() => break,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_error_text_quotes_the_description_like_go() {
        let e = russh::Error::ChannelOpenFailure(russh::ChannelOpenFailure::Other {
            code: 1,
            reason: "SOCKS5 is not enabled".into(),
        });
        assert_eq!(
            open_error_text(&e),
            r#"ssh: rejected: administratively prohibited ("SOCKS5 is not enabled")"#
        );
    }

    #[test]
    fn open_failure_keeps_the_kind_and_text() {
        let e = russh::Error::ChannelOpenFailure(russh::ChannelOpenFailure::ConnectFailed);
        let failure = OpenFailure::from(e);
        assert_eq!(failure.kind, OpenKind::ConnectionFailed);
        assert_eq!(
            failure.text.as_deref(),
            Some(r#"ssh: rejected: connect failed ("")"#)
        );
        assert_eq!(OpenFailure::no_tunnel().text, None);
    }
}
