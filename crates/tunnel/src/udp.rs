//! UDP forwarding over a `chisel` SSH channel: a Go `encoding/gob` stream of
//! `udpPacket{Src string, Payload []byte}` values (Go `share/tunnel/udp.go:9-33`).
//!
//! Only this one struct type is ever sent, so the codec is hand-rolled rather than a general gob
//! implementation. Golden bytes live in `fixtures/udp.json`.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::net::UdpSocket;
use tokio::task::JoinHandle;

/// Bind a UDP socket as Go does: on Windows, with ICMP port- and network-unreachable reporting
/// off (Go `net/fd_windows.go`: `SIO_UDP_CONNRESET`, `SIO_UDP_NETRESET`; go.dev/issue/5834 and
/// 68614). Otherwise a datagram to a closed port fails the socket's next receive with
/// WSAECONNRESET, and a relay reading it would stop (crs-k84). Elsewhere this is a plain bind.
pub async fn bind(addr: impl tokio::net::ToSocketAddrs) -> io::Result<UdpSocket> {
    let socket = UdpSocket::bind(addr).await?;
    quiet_icmp_errors(&socket)?;
    Ok(socket)
}

/// A socket bound on the unspecified address of `dst`'s family and connected to `dst`: the
/// exit end of one flow (decisions 0007 §4, 0013 §4), which then reaches that destination
/// alone.
pub async fn connected(dst: SocketAddr) -> io::Result<UdpSocket> {
    let socket = bind_any(dst.is_ipv4()).await?;
    socket.connect(dst).await?;
    Ok(socket)
}

/// Windows' ICMP-unreachable errors off on `socket`, as [`bind`] does; nothing elsewhere. For
/// sockets bound another way, such as `listen::udp`'s dual-stack listeners.
pub(crate) fn quiet_icmp_errors(socket: &UdpSocket) -> io::Result<()> {
    #[cfg(windows)]
    windows::no_icmp_unreachable_errors(socket)?;
    #[cfg(not(windows))]
    let _ = socket;
    Ok(())
}

/// [`bind`] on the unspecified address of one IP family, any port: the local end of a socket
/// that sends to IPv4 (`0.0.0.0:0`) or IPv6 (`[::]:0`) targets.
pub(crate) async fn bind_any(ipv4: bool) -> io::Result<UdpSocket> {
    let addr: SocketAddr = if ipv4 {
        ([0, 0, 0, 0], 0).into()
    } else {
        ([0u16; 8], 0).into()
    };
    bind(addr).await
}

#[cfg(windows)]
#[allow(unsafe_code)] // WSAIoctl; docs/security/unsafe.md
mod windows {
    use std::io;
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{SOCKET_ERROR, WSAIoctl};

    const IOC_IN: u32 = 0x8000_0000;
    const IOC_VENDOR: u32 = 0x1800_0000;
    const SIO_UDP_CONNRESET: u32 = IOC_IN | IOC_VENDOR | 12;
    const SIO_UDP_NETRESET: u32 = IOC_IN | IOC_VENDOR | 15;

    pub(super) fn no_icmp_unreachable_errors(socket: &impl AsRawSocket) -> io::Result<()> {
        for code in [SIO_UDP_CONNRESET, SIO_UDP_NETRESET] {
            let off: u32 = 0;
            let mut returned: u32 = 0;
            // SAFETY: a valid socket handle, a 4-byte input buffer, no output or overlapped I/O.
            let rc = unsafe {
                WSAIoctl(
                    socket.as_raw_socket() as usize,
                    code,
                    (&off as *const u32).cast(),
                    std::mem::size_of::<u32>() as u32,
                    std::ptr::null_mut(),
                    0,
                    &mut returned,
                    std::ptr::null_mut(),
                    None,
                )
            };
            if rc == SOCKET_ERROR {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
}

/// Await a UDP receive, retrying it on a ConnectionReset: the ICMP error Windows reports on a
/// socket's next receive. Go never sees one ([`bind`] turns them off, as Go does); skipping them
/// as well covers any socket not made by `bind`. Linux and macOS never report it on UDP, and every
/// other error (a connected flow's ECONNREFUSED included) is returned. `$recv` is re-evaluated
/// on each try, so it may borrow the receive buffer.
macro_rules! skip_resets {
    ($recv:expr) => {
        loop {
            match $recv.await {
                Err(e) if e.kind() == ::std::io::ErrorKind::ConnectionReset => continue,
                other => break other,
            }
        }
    };
}
pub(crate) use skip_resets;

/// One datagram and the source address it belongs to (`host:port`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Packet {
    pub src: String,
    pub payload: Vec<u8>,
}

/// gob type id Go assigns the first user type on a stream.
const TYPE_ID: u8 = 64;

/// The type-definition message gob sends once, before the first value of a stream
/// (wireType for `udpPacket` with fields `Src string`, `Payload []byte`).
const TYPE_DEFINITION: [u8; 43] = [
    0x2a, 0x7f, 0x03, 0x01, 0x01, 0x09, 0x75, 0x64, 0x70, 0x50, 0x61, 0x63, 0x6b, 0x65, 0x74, 0x01,
    0xff, 0x80, 0x00, 0x01, 0x02, 0x01, 0x03, 0x53, 0x72, 0x63, 0x01, 0x0c, 0x00, 0x01, 0x07, 0x50,
    0x61, 0x79, 0x6c, 0x6f, 0x61, 0x64, 0x01, 0x0a, 0x00, 0x00, 0x00,
];

/// Largest message Go's decoder accepts (`tooBig`, 1 GiB).
const MAX_MESSAGE: u64 = 1 << 30;

/// gob unsigned int: one byte below 128, else a negated byte count then big-endian bytes.
fn put_uint(out: &mut Vec<u8>, v: u64) {
    if v < 0x80 {
        out.push(v as u8);
        return;
    }
    let bytes = v.to_be_bytes();
    let skip = bytes.iter().take_while(|&&b| b == 0).count();
    out.push((8 - skip as u8).wrapping_neg());
    out.extend_from_slice(&bytes[skip..]);
}

fn put_bytes(out: &mut Vec<u8>, b: &[u8]) {
    put_uint(out, b.len() as u64);
    out.extend_from_slice(b);
}

/// Encodes packets for one stream; the first frame carries the type definition.
#[derive(Debug, Default)]
pub struct Encoder {
    sent_type: bool,
}

impl Encoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// The bytes Go's `gob.Encoder.Encode(udpPacket{src, payload})` writes: zero fields omitted.
    pub fn encode(&mut self, src: &str, payload: &[u8]) -> Vec<u8> {
        // type id 64 as a gob int is 128, i.e. uint 0xff 0x80.
        let mut body = vec![0xff, TYPE_ID * 2];
        let mut field = 0;
        let mut put_field = |body: &mut Vec<u8>, index: u64, value: &[u8]| {
            if !value.is_empty() {
                put_uint(body, index - field);
                field = index;
                put_bytes(body, value);
            }
        };
        put_field(&mut body, 1, src.as_bytes());
        put_field(&mut body, 2, payload);
        body.push(0);
        let mut out = Vec::with_capacity(TYPE_DEFINITION.len() + body.len() + 9);
        if !self.sent_type {
            out.extend_from_slice(&TYPE_DEFINITION);
            self.sent_type = true;
        }
        put_uint(&mut out, body.len() as u64);
        out.extend_from_slice(&body);
        out
    }
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// Cursor over one gob message body.
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        if self.0.len() < n {
            return Err(invalid("truncated gob message"));
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn uint(&mut self) -> io::Result<u64> {
        let b = self.take(1)?[0];
        if b < 0x80 {
            return Ok(u64::from(b));
        }
        let n = usize::from(b.wrapping_neg());
        if !(1..=8).contains(&n) {
            return Err(invalid(format!("bad gob uint length byte {b:#x}")));
        }
        Ok(self
            .take(n)?
            .iter()
            .fold(0, |a, &x| (a << 8) | u64::from(x)))
    }

    fn int(&mut self) -> io::Result<i64> {
        let u = self.uint()?;
        Ok(if u & 1 == 1 {
            !((u >> 1) as i64)
        } else {
            (u >> 1) as i64
        })
    }

    fn bytes(&mut self) -> io::Result<&'a [u8]> {
        let n = self.uint()?;
        self.take(usize::try_from(n).map_err(|_| invalid("gob length overflow"))?)
    }
}

/// Decode a value message body (after its type id): delta-coded fields 1 = Src, 2 = Payload.
fn decode_value(mut c: Cursor) -> io::Result<Packet> {
    let mut p = Packet::default();
    let mut field = 0;
    loop {
        let delta = c.uint()?;
        if delta == 0 {
            return Ok(p);
        }
        field += delta;
        match field {
            1 => {
                p.src = String::from_utf8(c.bytes()?.to_vec())
                    .map_err(|_| invalid("udpPacket source is not UTF-8"))?;
            }
            2 => p.payload = c.bytes()?.to_vec(),
            n => return Err(invalid(format!("unexpected udpPacket field {n}"))),
        }
    }
}

/// Read the next gob uint from a stream. `None` on a clean end of stream before its first byte.
async fn read_uint<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Option<u64>> {
    let mut first = [0u8; 1];
    if r.read(&mut first).await? == 0 {
        return Ok(None);
    }
    if first[0] < 0x80 {
        return Ok(Some(u64::from(first[0])));
    }
    let n = usize::from(first[0].wrapping_neg());
    if !(1..=8).contains(&n) {
        return Err(invalid(format!("bad gob uint length byte {:#x}", first[0])));
    }
    let mut buf = [0u8; 8];
    r.read_exact(&mut buf[8 - n..]).await?;
    Ok(Some(u64::from_be_bytes(buf)))
}

/// Read the next packet from a gob stream, skipping type definitions. `Ok(None)` is a clean end
/// of stream (between messages); a stream cut mid-message is an error.
pub async fn read_packet<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Option<Packet>> {
    loop {
        let Some(len) = read_uint(r).await? else {
            return Ok(None);
        };
        if len > MAX_MESSAGE {
            return Err(invalid("gob message too big"));
        }
        // Grow as bytes arrive, so a bogus length cannot reserve memory up front.
        let mut body = Vec::new();
        let got = r.take(len).read_to_end(&mut body).await?;
        if (got as u64) < len {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let mut c = Cursor(&body);
        if c.int()? < 0 {
            continue; // type definition
        }
        let p = decode_value(Cursor(c.0))?;
        return Ok(Some(p));
    }
}

// ---- forwarding ----

/// `CHISEL_UDP_MAX_SIZE`, `CHISEL_UDP_MAX_CONNS` and `CHISEL_UDP_DEADLINE`
/// (Go `tunnel_in_proxy_udp.go:47-54`, `tunnel_out_ssh_udp.go`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Largest datagram forwarded; longer ones are truncated by the read.
    pub max_size: usize,
    /// Peers remembered (entry side) and flows that wait for replies (exit side).
    pub max_conns: usize,
    /// How long a peer or flow lives without traffic.
    pub deadline: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_size: 9012,
            max_conns: 100,
            deadline: Duration::from_secs(15),
        }
    }
}

impl Limits {
    /// Read the three tunables with their Go defaults; `get` looks up an environment variable.
    pub fn from_env(get: &dyn Fn(&str) -> Option<String>) -> Self {
        let d = Limits::default();
        let int = |name: &str, default: usize| {
            get(&format!("CHISEL_{name}"))
                .and_then(|v| v.parse().ok())
                .unwrap_or(default)
        };
        Limits {
            max_size: int("UDP_MAX_SIZE", d.max_size),
            max_conns: int("UDP_MAX_CONNS", d.max_conns),
            deadline: chisel_core::duration::env_duration(get, "UDP_DEADLINE", d.deadline),
        }
    }
}

/// The write half of a channel and the encoder that goes with it.
struct Sink<W> {
    w: W,
    enc: Encoder,
}

impl<W: AsyncWrite + Unpin> Sink<W> {
    /// A sink for `w`, shared between the tasks that write packets to one channel.
    fn shared(w: W) -> Arc<tokio::sync::Mutex<Self>> {
        Arc::new(tokio::sync::Mutex::new(Sink {
            w,
            enc: Encoder::new(),
        }))
    }

    async fn send(&mut self, src: &str, payload: &[u8]) -> io::Result<()> {
        let frame = self.enc.encode(src, payload);
        self.w.write_all(&frame).await
    }
}

type SharedSink<S> = Arc<tokio::sync::Mutex<Sink<WriteHalf<S>>>>;

// -- exit side: the end that talks to the real UDP target --

/// One source's connected socket towards the target.
struct Flow {
    socket: Arc<UdpSocket>,
    /// Over the connection cap: no reader task, replies are dropped, swept when idle.
    write_only: bool,
    last_write: Instant,
    reader: Option<JoinHandle<()>>,
}

type Flows = Arc<Mutex<HashMap<String, Flow>>>;

/// Serve a UDP channel (Go `handleUDP`, `tunnel_in_proxy_udp.go:17-52`): every packet is written
/// from a per-source socket to `host_port`, and replies are sent back tagged with the source.
/// Returns when the channel ends or a flow cannot be dialled.
pub async fn handle<S>(stream: S, host_port: &str, limits: Limits) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (mut r, w) = tokio::io::split(stream);
    let sink = Sink::shared(w);
    let flows: Flows = Arc::default();
    let result = handle_writes(&mut r, host_port, limits, &sink, &flows).await;
    for (_, flow) in flows.lock().unwrap().drain() {
        if let Some(reader) = flow.reader {
            reader.abort();
        }
    }
    result
}

async fn handle_writes<S>(
    r: &mut ReadHalf<S>,
    host_port: &str,
    limits: Limits,
    sink: &SharedSink<S>,
    flows: &Flows,
) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let mut last_sweep = Instant::now() - Duration::from_secs(1);
    while let Some(p) = read_packet(r).await? {
        // Remove idle write-only flows (at most once a second), making room for new flows.
        if last_sweep.elapsed() >= Duration::from_secs(1) {
            last_sweep = Instant::now();
            sweep_write_only(flows, limits.deadline);
        }
        let socket = match existing_flow(flows, &p.src) {
            Some(s) => s,
            None => dial_flow(&p.src, host_port, limits, sink, flows).await?,
        };
        if socket.send(&p.payload).await.is_err() {
            // A broken flow (ICMP unreachable, ...) drops the flow, not the channel.
            remove_flow(flows, &p.src, &socket);
            continue;
        }
        if let Some(f) = flows.lock().unwrap().get_mut(&p.src)
            && f.write_only
        {
            f.last_write = Instant::now();
        }
    }
    Ok(())
}

fn existing_flow(flows: &Flows, src: &str) -> Option<Arc<UdpSocket>> {
    flows.lock().unwrap().get(src).map(|f| f.socket.clone())
}

/// Take `src`'s flow out of the table, but only if it is still the one using `socket`: a
/// newer flow for the same source stays.
fn take_flow(flows: &Flows, src: &str, socket: &Arc<UdpSocket>) -> Option<Flow> {
    let mut map = flows.lock().unwrap();
    if map.get(src).is_some_and(|f| Arc::ptr_eq(&f.socket, socket)) {
        map.remove(src)
    } else {
        None
    }
}

/// Remove `src`'s flow if it is still the one using `socket`, stopping its reply reader.
fn remove_flow(flows: &Flows, src: &str, socket: &Arc<UdpSocket>) {
    if let Some(reader) = take_flow(flows, src, socket).and_then(|f| f.reader) {
        reader.abort();
    }
}

fn sweep_write_only(flows: &Flows, deadline: Duration) {
    flows
        .lock()
        .unwrap()
        .retain(|_, f| !(f.write_only && f.last_write.elapsed() > deadline));
}

async fn dial_flow<S>(
    src: &str,
    host_port: &str,
    limits: Limits,
    sink: &SharedSink<S>,
    flows: &Flows,
) -> io::Result<Arc<UdpSocket>>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let target = tokio::net::lookup_host(host_port)
        .await?
        .next()
        .ok_or_else(|| io::Error::other(format!("lookup {host_port}: no such host")))?;
    let socket = bind_any(target.is_ipv4()).await?;
    socket.connect(target).await?;
    let socket = Arc::new(socket);
    let mut map = flows.lock().unwrap();
    // Go counts the new flow: readers are spawned while the table holds at most max_conns.
    let write_only = map.len() + 1 > limits.max_conns;
    let reader = (!write_only).then(|| {
        tokio::spawn(read_replies(
            src.to_string(),
            socket.clone(),
            limits,
            sink.clone(),
            flows.clone(),
        ))
    });
    map.insert(
        src.to_string(),
        Flow {
            socket: socket.clone(),
            write_only,
            last_write: Instant::now(),
            reader,
        },
    );
    Ok(socket)
}

/// Forward replies for one flow until none arrives within the deadline (Go `handleRead`).
async fn read_replies<S>(
    src: String,
    socket: Arc<UdpSocket>,
    limits: Limits,
    sink: SharedSink<S>,
    flows: Flows,
) where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let mut buf = vec![0u8; limits.max_size];
    loop {
        let recv = async { skip_resets!(socket.recv(&mut buf)) };
        let n = match tokio::time::timeout(limits.deadline, recv).await {
            Ok(Ok(n)) => n,
            _ => break,
        };
        if sink.lock().await.send(&src, &buf[..n]).await.is_err() {
            break;
        }
    }
    // Drop our own entry without aborting its reader: that would abort this very task.
    take_flow(&flows, &src, &socket);
}

// -- entry side: the end that listens for local UDP clients --

/// Peers that actually sent to the listener: only these may receive a return packet.
struct Peers {
    map: HashMap<String, (SocketAddr, Instant)>,
    max: usize,
    deadline: Duration,
}

impl Peers {
    /// Go `rememberPeer`: expire stale entries, evict the oldest when full.
    fn remember(&mut self, addr: SocketAddr) {
        let now = Instant::now();
        let deadline = self.deadline;
        self.map
            .retain(|_, (_, seen)| now.duration_since(*seen) <= deadline);
        let key = addr.to_string();
        if !self.map.contains_key(&key) && self.map.len() >= self.max {
            let oldest = self
                .map
                .iter()
                .min_by_key(|(_, (_, seen))| *seen)
                .map(|(k, _)| k.clone());
            if let Some(k) = oldest {
                self.map.remove(&k);
            }
        }
        self.map.insert(key, (addr, now));
    }

    /// Go `returnPeer`: exact string match, so client-supplied hostnames are never resolved.
    fn get(&mut self, src: &str) -> Option<SocketAddr> {
        let (addr, seen) = *self.map.get(src)?;
        if seen.elapsed() > self.deadline {
            self.map.remove(src);
            return None;
        }
        Some(addr)
    }
}

/// The live channel, if any; replaced whenever a send finds it gone.
struct Chan<S> {
    id: u64,
    sink: SharedSink<S>,
}

/// The listener's slot for its live channel.
type ChanSlot<S> = Arc<Mutex<Option<Chan<S>>>>;

/// Empty the slot if it still holds channel `id`: a channel opened since then stays.
fn forget_chan<S>(chan: &ChanSlot<S>, id: u64) {
    let mut c = chan.lock().unwrap();
    if c.as_ref().is_some_and(|c| c.id == id) {
        *c = None;
    }
}

/// Forward datagrams arriving on `socket` through a channel from `open` and write what comes
/// back to the peer that sent the request (Go `udpListener.run`, `tunnel_in_proxy_udp.go:90-190`).
/// The channel is opened on the first packet and reopened after it is lost. Runs until the
/// socket fails.
pub async fn listen<S, F, Fut>(socket: UdpSocket, limits: Limits, open: F) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
    F: Fn() -> Fut,
    Fut: Future<Output = io::Result<S>>,
{
    let socket = Arc::new(socket);
    let peers = Arc::new(Mutex::new(Peers {
        map: HashMap::new(),
        max: limits.max_conns,
        deadline: limits.deadline,
    }));
    let chan: ChanSlot<S> = Arc::default();
    let mut next_id = 0;
    let mut buf = vec![0u8; limits.max_size];
    loop {
        let (n, addr) = skip_resets!(socket.recv_from(&mut buf))?;
        peers.lock().unwrap().remember(addr);
        let current = chan
            .lock()
            .unwrap()
            .as_ref()
            .map(|c| (c.id, c.sink.clone()));
        let (id, sink) = match current {
            Some(c) => c,
            None => {
                let Ok(stream) = open().await else { continue };
                next_id += 1;
                let (r, w) = tokio::io::split(stream);
                let sink = Sink::shared(w);
                *chan.lock().unwrap() = Some(Chan {
                    id: next_id,
                    sink: sink.clone(),
                });
                tokio::spawn(return_packets(
                    r,
                    next_id,
                    socket.clone(),
                    peers.clone(),
                    chan.clone(),
                ));
                (next_id, sink)
            }
        };
        if sink
            .lock()
            .await
            .send(&addr.to_string(), &buf[..n])
            .await
            .is_err()
        {
            // Dropped packet; forget the channel so the next one opens a fresh one.
            forget_chan(&chan, id);
        }
    }
}

/// Write each packet from the channel back to its (observed) peer; clears the channel at the end.
async fn return_packets<S>(
    mut r: ReadHalf<S>,
    id: u64,
    socket: Arc<UdpSocket>,
    peers: Arc<Mutex<Peers>>,
    chan: ChanSlot<S>,
) where
    S: AsyncRead + AsyncWrite,
{
    while let Ok(Some(p)) = read_packet(&mut r).await {
        // p.src comes from the other end of the tunnel: never resolve it, only look it up.
        let peer = peers.lock().unwrap().get(&p.src);
        if let Some(peer) = peer
            && socket.send_to(&p.payload, peer).await.is_err()
        {
            break;
        }
    }
    forget_chan(&chan, id);
}

#[cfg(test)]
mod reset_tests {
    use super::*;
    use std::collections::VecDeque;

    /// A scripted receive: each call yields the next outcome; the buffer is the caller's.
    fn script(
        outcomes: Vec<io::Result<usize>>,
    ) -> impl FnMut(&mut [u8]) -> std::future::Ready<io::Result<usize>> {
        let mut q: VecDeque<_> = outcomes.into();
        move |_buf| std::future::ready(q.pop_front().expect("no more outcomes"))
    }

    /// Windows reports an ICMP port-unreachable as WSAECONNRESET on the socket's next receive
    /// (crs-k84). Go never sees it (net/fd_windows.go turns it off), so a relay loop must not stop.
    #[tokio::test]
    async fn a_connection_reset_does_not_end_a_receive() {
        let mut recv = script(vec![
            Err(io::ErrorKind::ConnectionReset.into()),
            Err(io::ErrorKind::ConnectionReset.into()),
            Ok(5),
        ]);
        let mut buf = [0u8; 8];
        assert_eq!(skip_resets!(recv(&mut buf)).unwrap(), 5);
    }

    /// Other errors still end it: on Linux a connected flow socket reports ECONNREFUSED after an
    /// ICMP port-unreachable, and Go's handleRead stops that flow too.
    #[tokio::test]
    async fn other_errors_still_end_a_receive() {
        let mut recv = script(vec![Err(io::ErrorKind::ConnectionRefused.into())]);
        let mut buf = [0u8; 8];
        let err = skip_resets!(recv(&mut buf)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::ConnectionRefused);
    }

    /// The socket itself: after a datagram to a closed port, the next receive must wait for data,
    /// not fail. Windows fails it with WSAECONNRESET unless SIO_UDP_CONNRESET is off, as Go sets
    /// it on every UDP socket; Linux and macOS never report it on an unconnected socket.
    #[tokio::test]
    async fn a_bound_socket_does_not_report_icmp_port_unreachable() {
        let closed = std::net::UdpSocket::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let socket = bind("127.0.0.1:0").await.unwrap();
        socket.send_to(b"x", closed).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut buf = [0u8; 16];
        let got =
            tokio::time::timeout(Duration::from_millis(300), socket.recv_from(&mut buf)).await;
        assert!(
            got.is_err(),
            "expected no datagram and no error, got {got:?}"
        );
    }
}

#[cfg(test)]
mod connected_tests {
    use super::*;

    /// A socket from [`connected`] sends to its destination and hears only from it.
    #[tokio::test]
    async fn a_connected_socket_talks_to_its_destination_alone() {
        let dest = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let other = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let socket = connected(dest.local_addr().unwrap()).await.unwrap();
        socket.send(b"ping").await.unwrap();
        let mut buf = [0u8; 16];
        let (n, from) = dest.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], b"ping");
        // A datagram from anyone else never reaches the socket.
        other.send_to(b"intruder", from).await.unwrap();
        dest.send_to(b"pong", from).await.unwrap();
        let n = socket.recv(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], b"pong");
    }

    #[tokio::test]
    async fn a_connected_socket_follows_the_destinations_family() {
        let v6 = UdpSocket::bind("[::1]:0").await;
        let Ok(dest) = v6 else { return };
        let socket = connected(dest.local_addr().unwrap()).await.unwrap();
        assert!(socket.local_addr().unwrap().is_ipv6());
    }
}
