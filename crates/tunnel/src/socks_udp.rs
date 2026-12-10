//! SOCKS5 `UDP ASSOCIATE` support shared by both ends (Go `share/tunnel/socks.go`,
//! `socks_udp.go`): the framing on the `socks-udp-v1` channel, the SOCKS UDP header parser, and
//! the exit side that talks to the real destinations.
//!
//! The channel carries `u32` big-endian length-prefixed SOCKS5 UDP datagrams (`RSV RSV FRAG ATYP
//! ADDR PORT DATA`) in both directions, after the exit's [`READY`] marker.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, WriteHalf};
use tokio::net::UdpSocket;
use tokio::task::JoinSet;

use crate::udp::Limits;

/// The `chisel` channel destination of a UDP association (`socks.go:16-18`); a separate name
/// keeps legacy peers from accepting it as an ordinary SOCKS stream.
pub const UDP_DESTINATION: &str = "socks-udp-v1";

/// Sent by the exit before any frame, so an old exit cannot cause a successful UDP reply.
pub const READY: &[u8] = b"chisel-socks-udp-v1\n";

/// SOCKS5 reply codes the entry sends.
pub const REP_SUCCESS: u8 = 0;
pub const REP_FAILURE: u8 = 1;
pub const REP_DENIED: u8 = 2;
pub const REP_UNSUPPORTED: u8 = 7;
pub const REP_BAD_ADDRESS: u8 = 8;

/// Go's `socksUDPLimits` (`socks.go:171-187`): the shared UDP tunables, where a zero value falls
/// back to the default and the size is capped at the largest UDP payload.
pub fn limits_from_env(get: &dyn Fn(&str) -> Option<String>) -> Limits {
    let d = Limits::default();
    let raw = Limits::from_env(get);
    let or_default = |v: usize, default: usize| if v == 0 { default } else { v };
    Limits {
        max_size: or_default(raw.max_size, d.max_size).min(65507),
        max_conns: or_default(raw.max_conns, d.max_conns),
        deadline: if raw.deadline.is_zero() {
            d.deadline
        } else {
            raw.deadline
        },
    }
}

/// [`limits_from_env`] over the process environment.
pub fn limits() -> Limits {
    limits_from_env(&|k| std::env::var(k).ok())
}

/// A SOCKS5 address: host (IP literal or domain), port, and its wire form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub host: String,
    pub port: u16,
    pub wire: Vec<u8>,
}

impl Address {
    /// `host:port`, bracketing IPv6 (`net.JoinHostPort`).
    pub fn destination(&self) -> String {
        join_host_port(&self.host, self.port)
    }
}

pub fn join_host_port(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// `ATYP ADDR PORT` for an observed endpoint (`socksIPPort`).
pub fn ip_port(ip: IpAddr, port: u16) -> Vec<u8> {
    let mut out = Vec::new();
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            out.push(1);
            out.extend(v4.octets());
        }
        IpAddr::V6(v6) => {
            out.push(4);
            out.extend(v6.octets());
        }
    }
    out.extend(port.to_be_bytes());
    out
}

fn bad_address() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "unsupported SOCKS address type")
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

/// Bytes after the ATYP byte for a given address type; `None` for an unknown type.
fn fixed_len(atyp: u8) -> Option<usize> {
    match atyp {
        1 => Some(4),
        4 => Some(16),
        _ => None,
    }
}

fn build(atyp: u8, wire: Vec<u8>) -> Address {
    let (host, body_end) = match atyp {
        3 => {
            let n = usize::from(wire[1]);
            (String::from_utf8_lossy(&wire[2..2 + n]).into_owned(), 2 + n)
        }
        1 => (
            IpAddr::from(<[u8; 4]>::try_from(&wire[1..5]).unwrap()).to_string(),
            5,
        ),
        _ => (
            IpAddr::from(<[u8; 16]>::try_from(&wire[1..17]).unwrap()).to_string(),
            17,
        ),
    };
    let port = u16::from_be_bytes([wire[body_end], wire[body_end + 1]]);
    Address { host, port, wire }
}

/// Read one address from a stream (Go `readSocksAddress`).
pub async fn read_address<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Address> {
    let atyp = r.read_u8().await?;
    let mut wire = vec![atyp];
    let n = match (fixed_len(atyp), atyp) {
        (Some(n), _) => n,
        (None, 3) => {
            let len = r.read_u8().await?;
            if len == 0 {
                return Err(invalid("empty SOCKS hostname"));
            }
            wire.push(len);
            usize::from(len)
        }
        _ => return Err(bad_address()),
    };
    let start = wire.len();
    wire.resize(start + n + 2, 0);
    r.read_exact(&mut wire[start..]).await?;
    Ok(build(atyp, wire))
}

/// Parse a SOCKS5 UDP datagram into its destination and payload (Go `parseSocksUDP`): fragments,
/// bad addresses and a zero port are errors.
pub fn parse_datagram(b: &[u8]) -> io::Result<(Address, &[u8])> {
    if b.len() < 4 || b[..3] != [0, 0, 0] {
        return Err(invalid("invalid or fragmented SOCKS UDP packet"));
    }
    let rest = &b[3..];
    let atyp = rest[0];
    let body = match (fixed_len(atyp), atyp) {
        (Some(n), _) => n,
        (None, 3) => {
            let len = *rest
                .get(1)
                .ok_or_else(|| invalid("short SOCKS UDP packet"))?;
            if len == 0 {
                return Err(invalid("empty SOCKS hostname"));
            }
            1 + usize::from(len)
        }
        _ => return Err(bad_address()),
    };
    let total = 1 + body + 2;
    if rest.len() < total {
        return Err(invalid("short SOCKS UDP packet"));
    }
    let addr = build(atyp, rest[..total].to_vec());
    if addr.port == 0 {
        return Err(invalid("zero SOCKS UDP destination port"));
    }
    Ok((addr, &rest[total..]))
}

/// Each datagram of a `vpn-udp@D` flow to `dst` (read from `from_flow`, `u16`-length framed), back
/// to the SOCKS5 entry as a frame with a UDP header naming `dst`. Shared by the exits that
/// serve an association over such flows: userspace VPN mode (to the server) and the server's
/// offer proxy (to a client). Returns when the flow or the entry ends.
pub async fn relay_replies<R, W>(
    mut from_flow: R,
    dst: SocketAddr,
    to_entry: Arc<tokio::sync::Mutex<W>>,
    max: usize,
) where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut reader = chisel_core::vpn::DatagramReader::new(max);
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        while let Some(datagram) = reader.next_datagram() {
            let chisel_core::vpn::Datagram::Data(payload) = datagram else {
                continue;
            };
            let mut packet = vec![0, 0, 0];
            packet.extend(ip_port(dst.ip(), dst.port()));
            packet.extend_from_slice(&payload);
            let mut sink = to_entry.lock().await;
            if write_frame(&mut *sink, &packet, max).await.is_err() {
                return;
            }
        }
        match from_flow.read(&mut buf).await {
            Ok(n @ 1..) => reader.push(&buf[..n]),
            _ => return,
        }
    }
}

/// Read one length-prefixed frame (Go `socksUDPStream.readPacket`).
pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R, max: usize) -> io::Result<Vec<u8>> {
    let n = r.read_u32().await? as usize;
    if n == 0 || n > max {
        return Err(invalid("invalid SOCKS UDP frame size"));
    }
    let mut b = vec![0u8; n];
    r.read_exact(&mut b).await?;
    Ok(b)
}

/// Write one length-prefixed frame as a single write, so callers holding a lock keep frames whole.
pub async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, b: &[u8], max: usize) -> io::Result<()> {
    if b.is_empty() || b.len() > max {
        return Err(invalid("invalid SOCKS UDP frame size"));
    }
    let mut out = Vec::with_capacity(4 + b.len());
    out.extend((b.len() as u32).to_be_bytes());
    out.extend_from_slice(b);
    w.write_all(&out).await
}

/// Go `socksUDPTooLarge` (`share/tunnel/socks.go:117-122`): whether a UDP read was an oversize
/// datagram, to be dropped rather than end the relay. Unix truncates the read, so `n` reaches
/// `max + 1` (the buffers have one spare byte); Windows refuses it with WSAEMSGSIZE (10040).
pub fn too_large(read: &io::Result<(usize, SocketAddr)>, max: usize) -> bool {
    match read {
        Ok((n, _)) => *n > max,
        Err(e) => cfg!(windows) && e.raw_os_error() == Some(WSAEMSGSIZE),
    }
}

/// Windows' "message too long" for a datagram larger than the receive buffer.
const WSAEMSGSIZE: i32 = 10040;

// ---- exit side ----

/// One destination with an active reply route.
struct Flow {
    addr: SocketAddr,
    last_seen: Instant,
}

struct Exit<S> {
    limits: Limits,
    flows: Mutex<HashMap<String, Flow>>,
    sink: tokio::sync::Mutex<WriteHalf<S>>,
}

impl<S> Exit<S> {
    /// Bound destination state without closing the sockets (Go `expire`): a protocol such as TFTP
    /// must keep its source port when the remote endpoint changes.
    fn expire(&self, flows: &mut HashMap<String, Flow>) {
        let deadline = self.limits.deadline;
        flows.retain(|_, f| f.last_seen.elapsed() < deadline);
    }

    /// Go `replyFlow`: the flow for this exact endpoint, else the latest request to that host.
    fn refresh_reply_flow(&self, from: SocketAddr) {
        let mut flows = self.flows.lock().unwrap();
        self.expire(&mut flows);
        let mut latest: Option<&mut Flow> = None;
        let mut exact = None;
        for (key, f) in flows.iter_mut() {
            if f.addr.ip() != from.ip() {
                continue;
            }
            if f.addr.port() == from.port() {
                exact = Some(key.clone());
                break;
            }
            if latest.as_ref().is_none_or(|l| f.last_seen > l.last_seen) {
                latest = Some(f);
            }
        }
        let now = Instant::now();
        match exact {
            Some(key) => flows.get_mut(&key).unwrap().last_seen = now,
            None => {
                if let Some(f) = latest {
                    f.last_seen = now;
                }
            }
        }
    }
}

type Sockets = HashMap<bool, Arc<UdpSocket>>;

/// Serve one association on the exit (Go `handleSocksUDP`): announce `READY`, then
/// [`relay_exit`]. Returns when the channel ends.
pub async fn serve_exit<S>(mut stream: S, limits: Limits) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    stream.write_all(READY).await?;
    relay_exit(stream, limits).await
}

/// The association itself: relay each framed datagram to its destination and each reply back.
/// Over a QUIC flow this is all of it: the flow's accept stands for `READY`, which as a
/// datagram could be lost.
pub async fn relay_exit<S>(stream: S, limits: Limits) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut r, w) = tokio::io::split(stream);
    let exit = Arc::new(Exit {
        limits,
        flows: Mutex::new(HashMap::new()),
        sink: tokio::sync::Mutex::new(w),
    });
    let mut sockets: Sockets = HashMap::new();
    // Dropping the set on return aborts every reply reader.
    let mut readers = JoinSet::new();
    loop {
        let b = read_frame(&mut r, limits.max_size).await?;
        let Ok((addr, payload)) = parse_datagram(&b) else {
            continue; // malformed datagrams do not end a valid association
        };
        write_out(&exit, &mut sockets, &mut readers, addr, payload).await;
    }
}

async fn resolve(host: &str, port: u16) -> io::Result<SocketAddr> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, port));
    }
    let timeout = chisel_core::duration::env_duration(
        &|k| std::env::var(k).ok(),
        "DIAL_TIMEOUT",
        Duration::from_secs(30),
    );
    let found = tokio::time::timeout(timeout, tokio::net::lookup_host((host, port)))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "lookup timed out"))??;
    found
        .into_iter()
        .next()
        .ok_or_else(|| io::Error::other(format!("lookup {host}: no such host")))
}

/// Go `socksUDPHandler.write`: send `payload` to `addr` from the association's socket for its
/// address family, creating the flow (up to `max_conns`) and the socket on demand.
async fn write_out<S>(
    exit: &Arc<Exit<S>>,
    sockets: &mut Sockets,
    readers: &mut JoinSet<()>,
    addr: Address,
    payload: &[u8],
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let key = addr.destination();
    let known = {
        let mut flows = exit.flows.lock().unwrap();
        exit.expire(&mut flows);
        match flows.get(&key) {
            Some(f) => Ok(f.addr),
            None => Err(flows.len() >= exit.limits.max_conns),
        }
    };
    let target = match known {
        Ok(t) => t,
        Err(true) => return, // hard cap: no unbounded destination state
        Err(false) => match resolve(&addr.host, addr.port).await {
            Ok(t) => t,
            Err(_) => return,
        },
    };
    let v4 = target.ip().to_canonical().is_ipv4();
    let socket = match sockets.get(&v4) {
        Some(s) => s.clone(),
        None => {
            let Ok(s) = crate::udp::bind_any(v4).await else {
                return;
            };
            let s = Arc::new(s);
            sockets.insert(v4, s.clone());
            readers.spawn(read_replies(exit.clone(), s.clone()));
            s
        }
    };
    exit.flows.lock().unwrap().insert(
        key.clone(),
        Flow {
            addr: target,
            last_seen: Instant::now(),
        },
    );
    let sent = tokio::time::timeout(exit.limits.deadline, socket.send_to(payload, target)).await;
    if !matches!(sent, Ok(Ok(_))) {
        exit.flows.lock().unwrap().remove(&key);
    }
}

/// Go `readReplies`: wrap each datagram from any destination in a SOCKS header naming the
/// responder, and send it up the channel.
async fn read_replies<S>(exit: Arc<Exit<S>>, socket: Arc<UdpSocket>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let max = exit.limits.max_size;
    let mut buf = vec![0u8; max + 1];
    loop {
        let read = crate::udp::skip_resets!(socket.recv_from(&mut buf));
        if too_large(&read, max) {
            continue;
        }
        let Ok((n, from)) = read else {
            return;
        };
        let mut packet = vec![0, 0, 0];
        packet.extend(ip_port(from.ip(), from.port()));
        if n > max - packet.len() {
            continue;
        }
        exit.refresh_reply_flow(from);
        packet.extend_from_slice(&buf[..n]);
        let mut sink = exit.sink.lock().await;
        if write_frame(&mut *sink, &packet, max).await.is_err() {
            let _ = sink.shutdown().await; // unblock the association's request reader
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    /// Go's socksUDPTooLarge (share/tunnel/socks.go:117-122): an oversize datagram is dropped,
    /// whether the read truncated it (Unix: n reaches max+1) or refused it (Windows:
    /// WSAEMSGSIZE, 10040), and neither ends the relay (crs-k84). Other errors are not drops.
    #[test]
    fn an_oversize_datagram_is_dropped_whether_truncated_or_refused() {
        let at: std::net::SocketAddr = "127.0.0.1:1".parse().unwrap();
        assert!(too_large(&Ok((11, at)), 10));
        assert!(!too_large(&Ok((10, at)), 10));
        assert!(!too_large(
            &Err(std::io::ErrorKind::ConnectionRefused.into()),
            10
        ));
        #[cfg(windows)]
        assert!(too_large(
            &Err(std::io::Error::from_raw_os_error(10040)),
            10
        ));
    }

    use super::*;

    fn datagram(addr: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut b = vec![0, 0, 0];
        b.extend(addr);
        b.extend(payload);
        b
    }

    #[test]
    fn parses_ipv4_ipv6_and_domain_destinations() {
        let v4 = datagram(&[1, 127, 0, 0, 1, 0, 53], b"hi");
        let (a, p) = parse_datagram(&v4).unwrap();
        assert_eq!((a.destination().as_str(), p), ("127.0.0.1:53", &b"hi"[..]));

        let mut six = vec![4];
        six.extend([0u8; 15]);
        six.extend([1, 0x1f, 0x90]);
        let (a, _) = parse_datagram(&datagram(&six, b"x")).unwrap();
        assert_eq!(a.destination(), "[::1]:8080");

        let dom = datagram(&[3, 3, b'a', b'.', b'b', 0, 80], b"");
        let (a, p) = parse_datagram(&dom).unwrap();
        assert_eq!((a.destination().as_str(), p.len()), ("a.b:80", 0));
    }

    #[test]
    fn rejects_fragments_short_packets_and_port_zero() {
        assert!(parse_datagram(&[0, 0, 1, 1, 1, 2, 3, 4, 0, 53]).is_err());
        assert!(parse_datagram(&[0, 0, 0, 1, 127, 0]).is_err());
        assert!(parse_datagram(&datagram(&[1, 127, 0, 0, 1, 0, 0], b"x")).is_err());
        assert!(parse_datagram(&datagram(&[3, 0, 0, 80], b"x")).is_err());
        assert!(parse_datagram(&datagram(&[9, 1, 2], b"x")).is_err());
    }

    #[tokio::test]
    async fn frames_round_trip_and_reject_bad_sizes() {
        let mut buf = Vec::new();
        write_frame(&mut buf, b"abc", 10).await.unwrap();
        assert_eq!(buf, [0, 0, 0, 3, b'a', b'b', b'c']);
        assert_eq!(read_frame(&mut &buf[..], 10).await.unwrap(), b"abc");
        assert!(read_frame(&mut &buf[..], 2).await.is_err());
        assert!(read_frame(&mut &[0u8, 0, 0, 0][..], 10).await.is_err());
        assert!(write_frame(&mut Vec::new(), b"", 10).await.is_err());
        assert!(
            write_frame(&mut Vec::new(), b"abcdefghijk", 10)
                .await
                .is_err()
        );
    }

    #[test]
    fn limits_clamp_like_go() {
        let get = |k: &str| match k {
            "CHISEL_UDP_MAX_SIZE" => Some("70000".to_string()),
            "CHISEL_UDP_MAX_CONNS" => Some("0".to_string()),
            _ => None,
        };
        let l = limits_from_env(&get);
        assert_eq!((l.max_size, l.max_conns), (65507, 100));
    }
}
