//! The server's SOCKS5 and HTTP proxies into offered networks (decision 0013 §5). An app on
//! the server host connects to one of them for an IP literal inside an offer; the proxy opens
//! a flow to the client that owns it ([`Offers::open`]) and pipes the two. The SOCKS5 proxy
//! also serves `UDP ASSOCIATE`: each destination of an association is a `vpn-udp@D` flow to
//! its owner. A host name goes to the owner of the offer whose domains answer for it, which
//! resolves it (§15.2); this server resolves nothing, and nothing outside the offers is
//! reached, never through the server's own network (§8).

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use chisel_core::log::Logger;
use chisel_core::mappings::Proto;
use chisel_core::vpn::encode_datagram;
use chisel_tunnel::Prefixed;
use chisel_tunnel::http_connect::{BAD_REQUEST, MAX_HEAD, Status, parse_connect, respond};
use chisel_tunnel::socks::{self, Target};
use chisel_tunnel::socks_relay::{self, Authenticator, OpenFailure};
use chisel_tunnel::socks_udp::{self, READY, UDP_DESTINATION, parse_datagram};
use chisel_tunnel::udp::Limits;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, DuplexStream, WriteHalf};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::Mutex;
use tokio::task::JoinSet;

use crate::log::{debug, info};
use crate::offer_flows::{Flow, FlowError};
use crate::vpn::Offers;

/// How much a channel to the in-process exit buffers each way.
const PIPE: usize = 64 * 1024;

/// Serve SOCKS5 `CONNECT`s on `listener`, and `UDP ASSOCIATE` relays on a UDP socket beside it,
/// until the listener fails; dropping the future ends every connection.
pub async fn serve_socks(listener: TcpListener, offers: Arc<Offers>, log: Logger) {
    let udp = match udp_beside(&listener).await {
        Ok(udp) => Some(udp),
        Err(e) => {
            if let Ok(addr) = listener.local_addr() {
                info!(
                    log,
                    "vpn: offer proxy: SOCKS5 UDP unavailable on {addr}: {e}"
                );
            }
            None
        }
    };
    serve_socks_over(listener, udp, offers, log).await;
}

/// The UDP socket on `listener`'s own port, for its `UDP ASSOCIATE` relays.
async fn udp_beside(listener: &TcpListener) -> io::Result<UdpSocket> {
    chisel_tunnel::listen::udp(&listener.local_addr()?.to_string()).await
}

/// [`serve_socks`] on sockets already bound; without `udp`, `CONNECT` only.
async fn serve_socks_over(
    listener: TcpListener,
    udp: Option<UdpSocket>,
    offers: Arc<Offers>,
    log: Logger,
) {
    let limits = socks_udp::limits();
    let relay_log = log.clone();
    let say: socks_relay::Log =
        Arc::new(move |line: &str| debug!(relay_log, "vpn: offer proxy: {line}"));
    let exit_log = log.clone();
    // With named consumers every connection logs in; without, none does.
    let auth: Option<Authenticator> = offers.has_consumers().then(|| {
        let offers = offers.clone();
        Arc::new(move |user: &[u8], pass: &[u8]| offers.authenticate(user, pass)) as Authenticator
    });
    let open = move |destination: &'static str, who: Option<String>| {
        let (offers, log) = (offers.clone(), exit_log.clone());
        async move { Ok::<_, OpenFailure>(exit(destination, who, offers, limits, log)) }
    };
    if let Err(e) = socks_relay::serve_with(listener, udp, limits, say, auth, open).await {
        debug!(log, "vpn: offer proxy: SOCKS5: {e}");
    }
}

/// The channel a SOCKS5 request opens: a pipe whose far end this proxy serves itself, as the
/// server's exit would serve a `socks` or `socks-udp-v1` channel.
fn exit(
    destination: &str,
    who: Option<String>,
    offers: Arc<Offers>,
    limits: Limits,
    log: Logger,
) -> DuplexStream {
    let (ours, theirs) = tokio::io::duplex(PIPE);
    let udp = destination == UDP_DESTINATION;
    tokio::spawn(async move {
        let mut theirs = theirs;
        let revoked = revoked(&offers, who.as_deref());
        let session = async {
            if udp {
                associate(theirs, who.as_deref(), &offers, limits, &log).await
            } else {
                socks_session(&mut theirs, who.as_deref(), &offers).await
            }
        };
        if let Err(e) = until_revoked(session, revoked).await {
            debug!(log, "vpn: offer proxy: {e}");
        }
    });
    ours
}

/// Completes when the consumer that logged in as `who` is gone or has another password after
/// a reload of the consumers file (crs-3j2z); never without a consumer.
fn revoked(offers: &Offers, who: Option<&str>) -> impl Future<Output = ()> {
    let watch = who.map(|name| offers.watch_consumer(name));
    async move {
        match watch {
            Some(watch) => watch.await,
            None => std::future::pending().await,
        }
    }
}

/// `session`, ended with an error when `revoked` completes first.
async fn until_revoked(
    session: impl Future<Output = io::Result<()>>,
    revoked: impl Future<Output = ()>,
) -> io::Result<()> {
    tokio::select! {
        served = session => served,
        () = revoked => Err(io::Error::other("the consumer's login was revoked")),
    }
}

/// Serve HTTP `CONNECT`s on `listener` until it fails; dropping the future ends every
/// connection.
pub async fn serve_http(listener: TcpListener, offers: Arc<Offers>, log: Logger) {
    serve(listener, offers, log, |conn, offers| async move {
        http_session(conn, &offers).await
    })
    .await;
}

/// Accept connections and run `session` on each, in a task of its own (the HTTP proxy's).
async fn serve<F, Fut>(listener: TcpListener, offers: Arc<Offers>, log: Logger, session: F)
where
    F: Fn(TcpStream, Arc<Offers>) -> Fut,
    Fut: std::future::Future<Output = io::Result<()>> + Send + 'static,
{
    let mut conns = JoinSet::new();
    loop {
        tokio::select! {
            accepted = chisel_tunnel::tcp::accept(&listener) => match accepted {
                Ok(conn) => {
                    let log = log.clone();
                    let served = session(conn, offers.clone());
                    conns.spawn(async move {
                        if let Err(e) = served.await {
                            debug!(log, "vpn: offer proxy: {e}");
                        }
                    });
                }
                Err(e) => {
                    debug!(log, "vpn: offer proxy accept: {e}");
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            },
            Some(_) = conns.join_next() => {}
        }
    }
}

/// Where a proxy request asks to go: an address, or a host name the owner of an offer
/// resolves (0013 §15.2); this server resolves nothing.
enum Wanted {
    Addr(SocketAddr),
    Name(String, u16),
}

impl Wanted {
    fn new(host: &str, port: u16) -> Wanted {
        match host.parse::<IpAddr>() {
            Ok(ip) => Wanted::Addr(SocketAddr::new(ip, port)),
            Err(_) => Wanted::Name(host.to_owned(), port),
        }
    }

    /// Open a TCP flow to it for `who`.
    async fn open(&self, offers: &Offers, who: Option<&str>) -> Result<Flow, FlowError> {
        match self {
            Wanted::Addr(dst) => offers.open_as(who, *dst, Proto::Tcp).await,
            Wanted::Name(name, port) => offers.open_name_as(who, name, *port, Proto::Tcp).await,
        }
    }
}

impl std::fmt::Display for Wanted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Wanted::Addr(dst) => write!(f, "{dst}"),
            Wanted::Name(name, port) => write!(f, "{name}:{port}"),
        }
    }
}

/// An IP literal's destination, or `None` for a name: a datagram to a name is dropped.
fn literal(host: &str, port: u16) -> Option<SocketAddr> {
    match Wanted::new(host, port) {
        Wanted::Addr(dst) => Some(dst),
        Wanted::Name(..) => None,
    }
}

async fn socks_session<S>(conn: &mut S, who: Option<&str>, offers: &Offers) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let wanted = match socks::accept(conn).await? {
        Target::Ip(dst) => Wanted::Addr(dst),
        Target::Domain(name, port) => Wanted::new(&name, port),
    };
    let mut flow = match wanted.open(offers, who).await {
        Ok(flow) => flow,
        Err(e) => {
            socks::reply(conn, e.socks_code(), None).await?;
            return Err(failed(&wanted, &e));
        }
    };
    socks::reply(conn, socks::SUCCESS, None).await?;
    chisel_tunnel::stats::copy_both(conn, &mut flow.stream).await?;
    Ok(())
}

/// One `UDP ASSOCIATE` (the exit side of `socks-udp-v1`): each framed SOCKS5 datagram goes to
/// its destination over a `vpn-udp@D` flow to the owner of the offer holding it, opened at the
/// first and kept while it lives; each reply comes back framed, with a header naming the
/// destination. A datagram to a name, to an address in no offer, refused for `@local`, or over
/// the flow limit is dropped, as a router would, and never sent on the server's own network.
async fn associate(
    stream: DuplexStream,
    who: Option<&str>,
    offers: &Offers,
    limits: Limits,
    log: &Logger,
) -> io::Result<()> {
    let mut stream = stream;
    stream.write_all(READY).await?;
    let (mut from_entry, to_entry) = tokio::io::split(stream);
    let to_entry = Arc::new(Mutex::new(to_entry));
    let mut flows: HashMap<SocketAddr, WriteHalf<Flow>> = HashMap::new();
    // Dropping the set on return ends every flow's reply reader.
    let mut readers = JoinSet::new();
    loop {
        let frame = socks_udp::read_frame(&mut from_entry, limits.max_size).await?;
        let Ok((addr, payload)) = parse_datagram(&frame) else {
            continue;
        };
        let Some(dst) = literal(&addr.host, addr.port) else {
            debug!(
                log,
                "vpn: offer proxy: UDP to {}: names are not resolved",
                addr.destination()
            );
            continue;
        };
        let mut framed = Vec::with_capacity(2 + payload.len());
        encode_datagram(payload, &mut framed);
        if let Some(flow) = flows.get_mut(&dst) {
            if flow.write_all(&framed).await.is_ok() {
                continue;
            }
            // The client closed the flow (idle past CHISEL_UDP_DEADLINE): open another.
            flows.remove(&dst);
        }
        if flows.len() >= limits.max_conns {
            continue;
        }
        let flow = match offers.open_as(who, dst, Proto::Udp).await {
            Ok(flow) => flow,
            Err(e) => {
                debug!(log, "vpn: offer proxy: UDP to {dst}: {e}");
                continue;
            }
        };
        let (from_flow, mut to_flow) = tokio::io::split(flow);
        if to_flow.write_all(&framed).await.is_err() {
            continue;
        }
        flows.insert(dst, to_flow);
        readers.spawn(socks_udp::relay_replies(
            from_flow,
            dst,
            to_entry.clone(),
            limits.max_size,
        ));
    }
}

async fn http_session(conn: TcpStream, offers: &Offers) -> io::Result<()> {
    let mut conn = Prefixed::new(conn);
    let head = match conn.read_head(MAX_HEAD).await {
        Ok(head) => head,
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            return respond(&mut conn, BAD_REQUEST).await;
        }
        Err(e) => return Err(e),
    };
    let (host, port) = match parse_connect(&head) {
        Ok(target) => target,
        Err(status) => return respond(&mut conn, status).await,
    };
    let who = if offers.has_consumers() {
        let consumer =
            proxy_login(&head).and_then(|(user, pass)| offers.authenticate(&user, &pass));
        if consumer.is_none() {
            conn.write_all(PROXY_AUTH_REQUIRED).await?;
            return Err(io::Error::other("CONNECT without a valid login"));
        }
        consumer
    } else {
        None
    };
    let revoked = revoked(offers, who.as_deref());
    let wanted = Wanted::new(&host, port);
    let mut flow = match wanted.open(offers, who.as_deref()).await {
        Ok(flow) => flow,
        Err(e) => {
            respond(&mut conn, status_of(&e)).await?;
            return Err(failed(&wanted, &e));
        }
    };
    conn.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
        .await?;
    until_revoked(
        async {
            chisel_tunnel::stats::copy_both(&mut conn, &mut flow.stream).await?;
            Ok(())
        },
        revoked,
    )
    .await
}

/// The answer to a `CONNECT` with no good login (RFC 7235 §3.2).
const PROXY_AUTH_REQUIRED: &[u8] = b"HTTP/1.1 407 Proxy Authentication Required\r\n\
Proxy-Authenticate: Basic realm=\"chisel\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

/// The user and password of a request head's `Proxy-Authorization: Basic` line.
fn proxy_login(head: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    use base64::Engine;
    let head = std::str::from_utf8(head).ok()?;
    let value = head.lines().skip(1).find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case("proxy-authorization")
            .then_some(value.trim())
    })?;
    let (scheme, encoded) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .ok()?;
    let at = decoded.iter().position(|&b| b == b':')?;
    Some((decoded[..at].to_vec(), decoded[at + 1..].to_vec()))
}

fn status_of(e: &FlowError) -> Status {
    match e.http_status() {
        400 => BAD_REQUEST,
        403 => Status(403, "Forbidden"),
        503 => Status(503, "Service Unavailable"),
        _ => Status(502, "Bad Gateway"),
    }
}

fn failed(wanted: &Wanted, e: &FlowError) -> io::Error {
    io::Error::other(format!("CONNECT {wanted}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::offer_flows::tests::{consumers, offering, offering_named, offering_with, sock};
    use chisel_core::log::Logger;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    fn quiet() -> Logger {
        Logger::new("server", false, None)
    }

    /// A proxy on a free port, over offers where `lab` offers `10.8.0.0/16` and `@local` may
    /// reach `allow`; the far end of every flow echoes.
    async fn proxy(
        socks: bool,
        allow: &[&str],
    ) -> (
        std::net::SocketAddr,
        Arc<crate::offer_flows::tests::Fake>,
        impl Drop,
    ) {
        proxy_limited(socks, allow, 8).await
    }

    /// [`proxy`] with at most `max_flows` concurrent flows to the offering client.
    async fn proxy_limited(
        socks: bool,
        allow: &[&str],
        max_flows: usize,
    ) -> (
        std::net::SocketAddr,
        Arc<crate::offer_flows::tests::Fake>,
        impl Drop,
    ) {
        proxy_over(socks, offering(allow, max_flows)).await
    }

    /// A proxy over `offering`'s offers.
    async fn proxy_over(
        socks: bool,
        (offers, fake, attached): (
            Offers,
            Arc<crate::offer_flows::tests::Fake>,
            crate::offer_flows::Attachment,
        ),
    ) -> (
        std::net::SocketAddr,
        Arc<crate::offer_flows::tests::Fake>,
        impl Drop,
    ) {
        proxy_picking(socks, any_port, (offers, fake, attached)).await
    }

    /// A TCP listener on a port the system picks.
    fn any_port() -> std::net::TcpListener {
        std::net::TcpListener::bind("127.0.0.1:0").unwrap()
    }

    /// [`proxy_over`] on a listener from `ports`.
    async fn proxy_picking(
        socks: bool,
        mut ports: impl FnMut() -> std::net::TcpListener,
        (offers, fake, attached): (
            Offers,
            Arc<crate::offer_flows::tests::Fake>,
            crate::offer_flows::Attachment,
        ),
    ) -> (
        std::net::SocketAddr,
        Arc<crate::offer_flows::tests::Fake>,
        impl Drop,
    ) {
        let offers = Arc::new(offers);
        let mut next = || {
            let listener = ports();
            listener.set_nonblocking(true).unwrap();
            TcpListener::from_std(listener).unwrap()
        };
        // Windows reserves port ranges per protocol, so a port TCP was given may be closed to
        // UDP. Those passed over stay bound, so the system does not offer one again.
        let mut passed_over = Vec::new();
        let (listener, udp) = loop {
            let listener = next();
            if !socks {
                break (listener, None);
            }
            match udp_beside(&listener).await {
                Ok(udp) => break (listener, Some(udp)),
                Err(e) => {
                    passed_over.push(listener);
                    assert!(passed_over.len() < 1000, "no port free for UDP too: {e}");
                }
            }
        };
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            if socks {
                serve_socks_over(listener, udp, offers, quiet()).await
            } else {
                serve_http(listener, offers, quiet()).await
            }
        });
        let echo = fake.clone();
        tokio::spawn(async move {
            loop {
                let far = echo.far.lock().unwrap().pop();
                if let Some(mut far) = far {
                    tokio::spawn(async move {
                        let mut buf = [0u8; 64];
                        while let Ok(n) = far.read(&mut buf).await {
                            if n == 0 || far.write_all(&buf[..n]).await.is_err() {
                                break;
                            }
                        }
                    });
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        });
        struct Guard(
            tokio::task::JoinHandle<()>,
            #[allow(dead_code)] crate::offer_flows::Attachment,
        );
        impl Drop for Guard {
            fn drop(&mut self) {
                self.0.abort();
            }
        }
        (addr, fake, Guard(task, attached))
    }

    /// A SOCKS5 `CONNECT` whose address field is `atyp_addr` (the type byte, then the address)
    /// and port `port`: the reply code, and the stream.
    async fn socks_request(
        proxy: std::net::SocketAddr,
        atyp_addr: &[u8],
        port: u16,
    ) -> (u8, TcpStream) {
        let mut conn = TcpStream::connect(proxy).await.unwrap();
        conn.write_all(&[5, 1, 0]).await.unwrap();
        let mut method = [0u8; 2];
        conn.read_exact(&mut method).await.unwrap();
        let mut req = vec![5, 1, 0];
        req.extend(atyp_addr);
        req.extend(port.to_be_bytes());
        conn.write_all(&req).await.unwrap();
        let mut reply = [0u8; 10];
        conn.read_exact(&mut reply).await.unwrap();
        (reply[1], conn)
    }

    /// A SOCKS5 `CONNECT` to an IPv4 destination: the reply code, and the stream.
    async fn socks_connect(proxy: std::net::SocketAddr, dst: &str) -> (u8, TcpStream) {
        let dst = sock(dst);
        let std::net::IpAddr::V4(ip) = dst.ip() else {
            panic!("v4 only")
        };
        let mut addr = vec![1];
        addr.extend(ip.octets());
        socks_request(proxy, &addr, dst.port()).await
    }

    /// A SOCKS5 `CONNECT` to a host name: the reply code, and the stream.
    async fn socks_connect_name(
        proxy: std::net::SocketAddr,
        name: &str,
        port: u16,
    ) -> (u8, TcpStream) {
        let mut addr = vec![3, u8::try_from(name.len()).unwrap()];
        addr.extend(name.as_bytes());
        socks_request(proxy, &addr, port).await
    }

    /// 0013 §15.2: a SOCKS5 `CONNECT` to a name under an offered domain is resolved by the
    /// owner, so the server sends the name, never an address.
    #[tokio::test]
    async fn socks_connects_to_a_name_the_owner_resolves() {
        let (addr, fake, _g) = proxy_over(true, offering_named(&["@local -> *.home.lan"])).await;
        let (code, mut conn) = socks_connect_name(addr, "nas.home.lan", 22).await;
        assert_eq!(code, socks::SUCCESS);
        conn.write_all(b"hello").await.unwrap();
        let mut got = [0u8; 5];
        conn.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"hello");
        assert_eq!(
            *fake.names.lock().unwrap(),
            [(Proto::Tcp, "nas.home.lan".to_owned(), 22)]
        );
        assert!(fake.opened.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn socks_refuses_a_name_no_offer_answers_for_or_policy_denies() {
        let (addr, fake, _g) = proxy_over(true, offering_named(&["@local -> *.home.lan"])).await;
        assert_eq!(
            socks_connect_name(addr, "example.com", 443).await.0,
            socks::ADDRESS_NOT_SUPPORTED
        );
        let (addr2, fake2, _g2) =
            proxy_over(true, offering_named(&["@local -> *.other.lan"])).await;
        assert_eq!(
            socks_connect_name(addr2, "nas.home.lan", 22).await.0,
            socks::NOT_ALLOWED
        );
        assert!(fake.names.lock().unwrap().is_empty());
        assert!(fake2.names.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn http_connects_to_a_name_the_owner_resolves_and_answers_failures_by_status() {
        let (addr, fake, _g) = proxy_over(false, offering_named(&["@local -> *.home.lan"])).await;
        let (status, mut conn) = http_connect(addr, "nas.home.lan:22").await;
        assert_eq!(status, "HTTP/1.1 200 Connection established");
        conn.write_all(b"hello").await.unwrap();
        let mut got = [0u8; 5];
        conn.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"hello");
        assert_eq!(
            *fake.names.lock().unwrap(),
            [(Proto::Tcp, "nas.home.lan".to_owned(), 22)]
        );
        assert_eq!(
            http_connect(addr, "example.com:443").await.0,
            "HTTP/1.1 400 Bad Request"
        );
        let (addr2, _f, _g2) = proxy_over(false, offering_named(&["@local -> *.other.lan"])).await;
        assert_eq!(
            http_connect(addr2, "nas.home.lan:22").await.0,
            "HTTP/1.1 403 Forbidden"
        );
    }

    /// 0013 §5: a SOCKS5 `CONNECT` into an offer reaches its owner.
    #[tokio::test]
    async fn socks_connects_into_an_offer() {
        let (addr, fake, _g) = proxy(true, &["@local -> 10.8.0.0/16"]).await;
        let (code, mut conn) = socks_connect(addr, "10.8.0.7:22").await;
        assert_eq!(code, 0);
        conn.write_all(b"hello").await.unwrap();
        let mut got = [0u8; 5];
        conn.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"hello");
        assert_eq!(fake.opened.lock().unwrap().len(), 1);
    }

    /// 0013 §5: outside the offers is network unreachable, no `@local` rule is not allowed,
    /// and a name is an address type the proxy does not serve.
    #[tokio::test]
    async fn socks_answers_each_failure_in_its_own_code() {
        let (addr, fake, _g) = proxy(true, &["@local -> 10.8.0.0/16"]).await;
        assert_eq!(socks_connect(addr, "8.8.8.8:53").await.0, 3);
        let (addr2, _f, _g2) = proxy(true, &[]).await;
        assert_eq!(socks_connect(addr2, "10.8.0.7:22").await.0, 2);
        let mut conn = TcpStream::connect(addr).await.unwrap();
        conn.write_all(&[5, 1, 0]).await.unwrap();
        let mut method = [0u8; 2];
        conn.read_exact(&mut method).await.unwrap();
        let name = b"db.internal";
        let mut req = vec![5, 1, 0, 3, name.len() as u8];
        req.extend(name);
        req.extend(22u16.to_be_bytes());
        conn.write_all(&req).await.unwrap();
        let mut reply = [0u8; 10];
        conn.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply[1], 8);
        assert!(fake.opened.lock().unwrap().is_empty());
    }

    async fn http_connect(proxy: std::net::SocketAddr, target: &str) -> (String, TcpStream) {
        let mut conn = TcpStream::connect(proxy).await.unwrap();
        conn.write_all(format!("CONNECT {target} HTTP/1.1\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            conn.read_exact(&mut b).await.unwrap();
            head.push(b[0]);
        }
        let status = String::from_utf8(head)
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .to_owned();
        (status, conn)
    }

    /// 0013 §5: an HTTP `CONNECT` into an offer reaches its owner, and each failure is its
    /// status: a name 400, outside the offers 502, no `@local` rule 403.
    #[tokio::test]
    async fn http_connects_into_an_offer_and_answers_failures_by_status() {
        let (addr, _fake, _g) = proxy(false, &["@local -> 10.8.0.0/16"]).await;
        let (status, mut conn) = http_connect(addr, "10.8.0.7:22").await;
        assert_eq!(status, "HTTP/1.1 200 Connection established");
        conn.write_all(b"hello").await.unwrap();
        let mut got = [0u8; 5];
        conn.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"hello");
        assert_eq!(
            http_connect(addr, "8.8.8.8:53").await.0,
            "HTTP/1.1 502 Bad Gateway"
        );
        assert_eq!(
            http_connect(addr, "db.internal:22").await.0,
            "HTTP/1.1 400 Bad Request"
        );
        let (addr2, _f, _g2) = proxy(false, &[]).await;
        assert_eq!(
            http_connect(addr2, "10.8.0.7:22").await.0,
            "HTTP/1.1 403 Forbidden"
        );
    }

    /// A SOCKS5 `UDP ASSOCIATE`: the TCP connection that holds it open, and the relay's
    /// address, from the reply.
    async fn associate(proxy: std::net::SocketAddr) -> (TcpStream, std::net::SocketAddr) {
        let mut conn = TcpStream::connect(proxy).await.unwrap();
        conn.write_all(&[5, 1, 0]).await.unwrap();
        let mut method = [0u8; 2];
        conn.read_exact(&mut method).await.unwrap();
        conn.write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0])
            .await
            .unwrap();
        let mut reply = [0u8; 10];
        conn.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply[1], 0, "UDP ASSOCIATE refused: {reply:?}");
        let port = u16::from_be_bytes([reply[8], reply[9]]);
        (conn, std::net::SocketAddr::from(([127, 0, 0, 1], port)))
    }

    /// A SOCKS5 UDP datagram to the IPv4 `dst`.
    fn udp_packet(dst: &str, payload: &[u8]) -> Vec<u8> {
        let dst = sock(dst);
        let std::net::IpAddr::V4(ip) = dst.ip() else {
            panic!("v4 only")
        };
        let mut packet = vec![0, 0, 0, 1];
        packet.extend(ip.octets());
        packet.extend(dst.port().to_be_bytes());
        packet.extend(payload);
        packet
    }

    /// crs-q330: a port that is free for TCP may not be for UDP (Windows reserves port ranges
    /// per protocol), so the test proxy must listen on one that is free for both.
    #[tokio::test]
    async fn socks_udp_test_proxy_passes_over_a_port_that_udp_cannot_have() {
        let tcp_only = any_port();
        // Held here, or already by someone else: either way UDP cannot have it.
        let _held = std::net::UdpSocket::bind(tcp_only.local_addr().unwrap());
        let mut first = Some(tcp_only);
        let (addr, _fake, _g) = proxy_picking(
            true,
            move || first.take().unwrap_or_else(any_port),
            offering(&["@local -> 10.8.0.0/16"], 8),
        )
        .await;
        associate(addr).await;
    }

    /// 0013 §5: a SOCKS5 `UDP ASSOCIATE` relays datagrams into an offer, through a
    /// `vpn-udp@D` flow to its owner, and each reply comes back naming its source.
    #[tokio::test]
    async fn socks_udp_associate_relays_datagrams_into_an_offer() {
        let (addr, fake, _g) = proxy(true, &["@local -> 10.8.0.0/16"]).await;
        let (_hold, relay) = associate(addr).await;
        let app = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        app.send_to(&udp_packet("10.8.0.7:5353", b"hello"), relay)
            .await
            .unwrap();
        let mut buf = [0u8; 128];
        let (n, _) = tokio::time::timeout(Duration::from_secs(5), app.recv_from(&mut buf))
            .await
            .expect("a reply")
            .unwrap();
        assert_eq!(&buf[..n], &udp_packet("10.8.0.7:5353", b"hello")[..]);
        assert_eq!(
            *fake.opened.lock().unwrap(),
            [(Proto::Udp, sock("10.8.0.7:5353"))]
        );
    }

    /// 0013 §5, §8: the proxy is for offered networks only and never becomes a way out through
    /// the server's own network: a datagram to an address in no offer, to a reserved prefix, to
    /// a name, or without an `@local` rule is dropped, opens no flow, and reaches no socket on
    /// the server's side.
    #[tokio::test]
    async fn socks_udp_never_falls_back_to_the_servers_own_network() {
        let local = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let local_addr = local.local_addr().unwrap();
        let (addr, fake, _g) = proxy(true, &["@local -> 10.8.0.0/16"]).await;
        let (_hold, relay) = associate(addr).await;
        let app = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        // In no offer, but a real socket on this machine would take it.
        app.send_to(&udp_packet(&local_addr.to_string(), b"out"), relay)
            .await
            .unwrap();
        app.send_to(&udp_packet("8.8.8.8:53", b"out"), relay)
            .await
            .unwrap();
        // A name: not resolved.
        let mut named = vec![0, 0, 0, 3, 11];
        named.extend(b"db.internal");
        named.extend(53u16.to_be_bytes());
        named.extend(b"out");
        app.send_to(&named, relay).await.unwrap();
        let mut buf = [0u8; 64];
        let silent = |r: Result<_, _>| r.is_err();
        assert!(silent(
            tokio::time::timeout(Duration::from_millis(300), local.recv_from(&mut buf)).await
        ));
        assert!(silent(
            tokio::time::timeout(Duration::from_millis(100), app.recv_from(&mut buf)).await
        ));
        assert!(fake.opened.lock().unwrap().is_empty());
        // No `@local` rule: an offer's own address is refused as well.
        let (addr2, fake2, _g2) = proxy(true, &[]).await;
        let (_hold2, relay2) = associate(addr2).await;
        app.send_to(&udp_packet("10.8.0.7:5353", b"no"), relay2)
            .await
            .unwrap();
        assert!(silent(
            tokio::time::timeout(Duration::from_millis(300), app.recv_from(&mut buf)).await
        ));
        assert!(fake2.opened.lock().unwrap().is_empty());
    }

    /// 0013 §5: the per-client flow limit holds for an association's flows: beyond it a
    /// datagram is dropped, not queued.
    #[tokio::test]
    async fn socks_udp_flows_count_against_the_clients_flow_limit() {
        let (addr, fake, _g) = proxy_limited(true, &["@local -> 10.8.0.0/16"], 1).await;
        let (_hold, relay) = associate(addr).await;
        let app = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        app.send_to(&udp_packet("10.8.0.7:1", b"one"), relay)
            .await
            .unwrap();
        let mut buf = [0u8; 64];
        tokio::time::timeout(Duration::from_secs(5), app.recv_from(&mut buf))
            .await
            .expect("the first flow answers")
            .unwrap();
        app.send_to(&udp_packet("10.8.0.8:2", b"two"), relay)
            .await
            .unwrap();
        let second =
            tokio::time::timeout(Duration::from_millis(300), app.recv_from(&mut buf)).await;
        assert!(second.is_err(), "a second flow opened beyond the limit");
        assert_eq!(fake.opened.lock().unwrap().len(), 1);
    }

    /// A SOCKS5 greeting offering `methods`, then (for method 2) the user and password; the
    /// server's method choice and the sub-negotiation status, `None` when none was sent.
    async fn socks_login(
        conn: &mut TcpStream,
        methods: &[u8],
        login: Option<(&str, &str)>,
    ) -> (u8, Option<u8>) {
        let mut greeting = vec![5, methods.len() as u8];
        greeting.extend(methods);
        conn.write_all(&greeting).await.unwrap();
        let mut chosen = [0u8; 2];
        conn.read_exact(&mut chosen).await.unwrap();
        let Some((user, pass)) = login.filter(|_| chosen[1] == 2) else {
            return (chosen[1], None);
        };
        let mut auth = vec![1, user.len() as u8];
        auth.extend(user.as_bytes());
        auth.push(pass.len() as u8);
        auth.extend(pass.as_bytes());
        conn.write_all(&auth).await.unwrap();
        let mut status = [0u8; 2];
        conn.read_exact(&mut status).await.unwrap();
        (chosen[1], Some(status[1]))
    }

    /// A SOCKS5 `CONNECT` to `dst` on a logged-in connection: the reply code.
    async fn socks_connect_code(conn: &mut TcpStream, dst: &str) -> u8 {
        let dst = sock(dst);
        let std::net::IpAddr::V4(ip) = dst.ip() else {
            panic!("v4 only")
        };
        let mut request = vec![5, 1, 0, 1];
        request.extend(ip.octets());
        request.extend(dst.port().to_be_bytes());
        conn.write_all(&request).await.unwrap();
        let mut reply = [0u8; 10];
        conn.read_exact(&mut reply).await.unwrap();
        reply[1]
    }

    fn two_consumers() -> crate::offer_flows::FlowConfig {
        consumers(&[
            ("ann", "s3cret", &["@local -> 10.8.0.0/16:22/tcp"]),
            ("bob", "hunter2", &["@local -> 10.8.0.0/16:80/tcp"]),
        ])
    }

    /// crs-wwxa.19: with named consumers the SOCKS5 proxy takes only user and password,
    /// refuses a wrong one, and a consumer reaches what its own rules allow.
    #[tokio::test]
    async fn socks_with_consumers_needs_a_login_and_applies_the_consumers_rules() {
        let (addr, fake, _g) = proxy_over(true, offering_with(two_consumers())).await;
        let mut anon = TcpStream::connect(addr).await.unwrap();
        assert_eq!(socks_login(&mut anon, &[0], None).await, (255, None));
        let mut wrong = TcpStream::connect(addr).await.unwrap();
        let (method, status) = socks_login(&mut wrong, &[0, 2], Some(("ann", "nope"))).await;
        assert_eq!((method, status.is_some_and(|s| s != 0)), (2, true));
        let mut ann = TcpStream::connect(addr).await.unwrap();
        assert_eq!(
            socks_login(&mut ann, &[0, 2], Some(("ann", "s3cret"))).await,
            (2, Some(0))
        );
        assert_eq!(socks_connect_code(&mut ann, "10.8.0.7:22").await, 0);
        ann.write_all(b"hi").await.unwrap();
        let mut got = [0u8; 2];
        ann.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"hi");
        let mut again = TcpStream::connect(addr).await.unwrap();
        socks_login(&mut again, &[2], Some(("ann", "s3cret"))).await;
        assert_eq!(
            socks_connect_code(&mut again, "10.8.0.7:80").await,
            2,
            "ann may not reach :80"
        );
        assert_eq!(fake.opened.lock().unwrap().len(), 1);
    }

    /// A `CONNECT` head with an optional `Proxy-Authorization: Basic` login; the status line.
    async fn http_login(addr: std::net::SocketAddr, dst: &str, login: Option<&str>) -> String {
        let mut conn = TcpStream::connect(addr).await.unwrap();
        let mut head = format!("CONNECT {dst} HTTP/1.1\r\nHost: {dst}\r\n");
        if let Some(login) = login {
            head += &format!("Proxy-Authorization: Basic {}\r\n", base64_of(login));
        }
        conn.write_all(format!("{head}\r\n").as_bytes())
            .await
            .unwrap();
        let mut got = vec![0u8; 256];
        let n = conn.read(&mut got).await.unwrap();
        let text = String::from_utf8_lossy(&got[..n]).into_owned();
        text.lines().next().unwrap_or_default().to_owned()
    }

    fn base64_of(text: &str) -> String {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(text)
    }

    /// crs-wwxa.19: the HTTP proxy answers 407 without a good `Proxy-Authorization`, and a
    /// consumer's own rules decide the rest.
    #[tokio::test]
    async fn http_with_consumers_needs_proxy_authorization_and_applies_the_rules() {
        let (addr, _fake, _g) = proxy_over(false, offering_with(two_consumers())).await;
        let proxy_auth = "HTTP/1.1 407 Proxy Authentication Required";
        assert_eq!(http_login(addr, "10.8.0.7:22", None).await, proxy_auth);
        assert_eq!(
            http_login(addr, "10.8.0.7:22", Some("ann:nope")).await,
            proxy_auth
        );
        assert_eq!(
            http_login(addr, "10.8.0.7:22", Some("ann:s3cret")).await,
            "HTTP/1.1 200 Connection established"
        );
        assert_eq!(
            http_login(addr, "10.8.0.7:80", Some("ann:s3cret")).await,
            "HTTP/1.1 403 Forbidden"
        );
    }

    /// crs-wwxa.19: a UDP association is its control connection's consumer: a consumer whose
    /// rules allow UDP is relayed, one whose rules do not is dropped, and an unauthenticated
    /// connection is refused outright.
    #[tokio::test]
    async fn socks_udp_associate_with_consumers_is_the_logged_in_consumers() {
        let mut config = two_consumers();
        config.consumers.as_mut().unwrap().insert(
            "cy".into(),
            crate::offer_flows::ConsumerEntry {
                password: "pw".into(),
                allow: vec!["@local -> 10.8.0.0/16/udp".parse().unwrap()],
                deny: Vec::new(),
            },
        );
        let (addr, fake, _g) = proxy_over(true, offering_with(config)).await;
        let mut anon = TcpStream::connect(addr).await.unwrap();
        assert_eq!(socks_login(&mut anon, &[0], None).await, (255, None));
        let app = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut buf = [0u8; 64];
        let associate_as = |user: &'static str, pass: &'static str| async move {
            let mut ctl = TcpStream::connect(addr).await.unwrap();
            socks_login(&mut ctl, &[2], Some((user, pass))).await;
            ctl.write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0])
                .await
                .unwrap();
            let mut reply = [0u8; 10];
            ctl.read_exact(&mut reply).await.unwrap();
            assert_eq!(reply[1], 0);
            let port = u16::from_be_bytes([reply[8], reply[9]]);
            (ctl, std::net::SocketAddr::from(([127, 0, 0, 1], port)))
        };
        let (bob, bob_relay) = associate_as("bob", "hunter2").await;
        app.send_to(&udp_packet("10.8.0.7:80", b"x"), bob_relay)
            .await
            .unwrap();
        let dropped =
            tokio::time::timeout(Duration::from_millis(300), app.recv_from(&mut buf)).await;
        assert!(
            dropped.is_err(),
            "a datagram outside the consumer's rules was relayed"
        );
        assert!(fake.opened.lock().unwrap().is_empty());
        // The relay routes by the app's address, so bob's association must end first.
        drop(bob);
        tokio::time::sleep(Duration::from_millis(200)).await;
        let (_cy, cy_relay) = associate_as("cy", "pw").await;
        app.send_to(&udp_packet("10.8.0.7:80", b"y"), cy_relay)
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), app.recv_from(&mut buf))
            .await
            .expect("the consumer allowed UDP is answered")
            .unwrap();
    }
}
