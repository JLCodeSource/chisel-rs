//! `chisel_tunnel::udp` forwarding in process: [`handle`] (the exit side, Go `handleUDP`) and
//! [`listen`] (the entry side, Go `udpListener`) over a `tokio::io::duplex` channel, with real
//! UDP sockets on loopback for the targets and the peers. The conformance suite covers the same
//! code end to end; these pin the flow cap, the deadlines, the write-only sweep, the peer table
//! and the channel reopen without starting a binary.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use chisel_tunnel::udp::{Encoder, Limits, Packet, handle, listen, read_packet};
use tokio::io::{AsyncWriteExt, DuplexStream, ReadHalf, WriteHalf};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

/// How long a test waits for something that should happen.
const SOON: Duration = Duration::from_secs(2);
/// How long a test waits to be sure something does not happen.
const QUIET: Duration = Duration::from_millis(300);

async fn within<T>(what: &str, fut: impl Future<Output = T>) -> T {
    tokio::time::timeout(SOON, fut)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
}

async fn never<T: std::fmt::Debug>(what: &str, fut: impl Future<Output = T>) {
    if let Ok(got) = tokio::time::timeout(QUIET, fut).await {
        panic!("expected no {what}, got {got:?}");
    }
}

fn limits(max_conns: usize, deadline: Duration) -> Limits {
    Limits {
        max_conns,
        deadline,
        ..Limits::default()
    }
}

/// A UDP echo server on loopback that also reports the source address of every datagram.
async fn echo_target() -> (SocketAddr, mpsc::UnboundedReceiver<SocketAddr>) {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let addr = socket.local_addr().unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut buf = [0u8; 2048];
        while let Ok((n, from)) = socket.recv_from(&mut buf).await {
            let _ = tx.send(from);
            let _ = socket.send_to(&buf[..n], from).await;
        }
    });
    (addr, rx)
}

/// The far end of a channel: what the other side of the tunnel writes and reads.
struct Far {
    r: ReadHalf<DuplexStream>,
    w: WriteHalf<DuplexStream>,
    enc: Encoder,
}

impl Far {
    fn new(stream: DuplexStream) -> Self {
        let (r, w) = tokio::io::split(stream);
        Far {
            r,
            w,
            enc: Encoder::new(),
        }
    }

    async fn send(&mut self, src: &str, payload: &[u8]) {
        let frame = self.enc.encode(src, payload);
        self.w.write_all(&frame).await.unwrap();
    }

    async fn recv(&mut self) -> io::Result<Option<Packet>> {
        read_packet(&mut self.r).await
    }

    async fn packet(&mut self) -> Packet {
        within("a packet on the channel", self.recv())
            .await
            .unwrap()
            .expect("the channel ended")
    }
}

fn packet(src: &str, payload: &[u8]) -> Packet {
    Packet {
        src: src.to_string(),
        payload: payload.to_vec(),
    }
}

// ---- handle: the exit side ----

/// [`handle`] serving one end of a duplex channel towards `target`; the test holds the other.
fn start_handle(target: &str, limits: Limits) -> (Far, tokio::task::JoinHandle<io::Result<()>>) {
    let (near, far) = tokio::io::duplex(64 * 1024);
    let target = target.to_string();
    let task = tokio::spawn(async move { handle(near, &target, limits).await });
    (Far::new(far), task)
}

const A: &str = "10.0.0.1:1111";
const B: &str = "10.0.0.2:2222";

#[tokio::test]
async fn handle_sends_each_source_from_its_own_socket_and_tags_the_replies() {
    let (target, mut seen) = echo_target().await;
    let (mut far, _task) = start_handle(&target.to_string(), Limits::default());
    far.send(A, b"ping").await;
    assert_eq!(far.packet().await, packet(A, b"ping"));
    far.send(B, b"pong").await;
    assert_eq!(far.packet().await, packet(B, b"pong"));
    far.send(A, b"again").await;
    assert_eq!(far.packet().await, packet(A, b"again"));
    let (a1, b1, a2) = (
        within("a", seen.recv()).await,
        within("b", seen.recv()).await,
        within("a again", seen.recv()).await,
    );
    assert_ne!(a1, b1, "two sources share one flow socket");
    assert_eq!(a1, a2, "a source's second datagram left from a new socket");
}

/// Go reads replies for at most `CHISEL_UDP_MAX_CONNS` flows; the flows beyond it still send
/// but their replies are dropped.
#[tokio::test]
async fn handle_forwards_no_replies_for_flows_beyond_max_conns() {
    let (target, mut seen) = echo_target().await;
    let (mut far, _task) = start_handle(&target.to_string(), limits(1, Duration::from_secs(15)));
    far.send(A, b"a").await;
    assert_eq!(far.packet().await, packet(A, b"a"));
    far.send(B, b"b").await;
    within("a", seen.recv()).await;
    within("the target to receive b", seen.recv()).await;
    never("reply to the write-only flow", far.recv()).await;
    far.send(A, b"a2").await;
    assert_eq!(far.packet().await, packet(A, b"a2"));
}

/// A flow with no reply within the deadline ends; the source's next datagram dials a new one.
#[tokio::test]
async fn handle_redials_a_flow_after_its_reply_deadline() {
    let (target, mut seen) = echo_target().await;
    let (mut far, _task) =
        start_handle(&target.to_string(), limits(10, Duration::from_millis(200)));
    far.send(A, b"1").await;
    assert_eq!(far.packet().await, packet(A, b"1"));
    let first = within("1", seen.recv()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    far.send(A, b"2").await;
    assert_eq!(far.packet().await, packet(A, b"2"));
    assert_ne!(within("2", seen.recv()).await, first);
}

/// Write-only flows have no reader to time them out: they are swept (at most once a second)
/// once idle past the deadline, and a busy one is kept.
#[tokio::test]
async fn handle_sweeps_idle_write_only_flows() {
    let (target, mut seen) = echo_target().await;
    let (mut far, _task) = start_handle(&target.to_string(), limits(0, Duration::from_millis(200)));
    far.send(A, b"1").await;
    let first = within("1", seen.recv()).await;
    far.send(A, b"2").await;
    assert_eq!(within("2", seen.recv()).await, first, "kept while busy");
    tokio::time::sleep(Duration::from_millis(1100)).await;
    far.send(A, b"3").await;
    assert_ne!(within("3", seen.recv()).await, first, "not swept when idle");
    never("reply to a write-only flow", far.recv()).await;
}

#[tokio::test]
async fn handle_returns_when_the_channel_ends() {
    let (target, _seen) = echo_target().await;
    let (mut far, task) = start_handle(&target.to_string(), Limits::default());
    far.send(A, b"x").await;
    far.packet().await;
    drop(far);
    within("handle to return", task).await.unwrap().unwrap();
}

#[tokio::test]
async fn handle_fails_on_a_channel_cut_mid_message() {
    let (target, _seen) = echo_target().await;
    let (mut far, task) = start_handle(&target.to_string(), Limits::default());
    let frame = far.enc.encode(A, b"payload");
    far.w.write_all(&frame[..frame.len() - 3]).await.unwrap();
    drop(far);
    let err = within("handle to fail", task).await.unwrap().unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
}

#[tokio::test]
async fn handle_fails_when_the_target_cannot_be_dialled() {
    let (mut far, task) = start_handle("127.0.0.1:notaport", Limits::default());
    far.send(A, b"x").await;
    within("handle to fail", task).await.unwrap().unwrap_err();
}

// ---- listen: the entry side ----

/// [`listen`] on a loopback socket whose channels are duplex streams: each `open` hands the
/// far end to the test (`chans`), the first `fail_opens` opens fail, and `opens` counts them.
struct Entry {
    addr: SocketAddr,
    chans: mpsc::UnboundedReceiver<Far>,
    opens: Arc<AtomicUsize>,
}

async fn start_listen(limits: Limits, fail_opens: usize) -> Entry {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let addr = socket.local_addr().unwrap();
    let (tx, chans) = mpsc::unbounded_channel();
    let opens = Arc::new(AtomicUsize::new(0));
    let count = opens.clone();
    tokio::spawn(listen(socket, limits, move || {
        let tx = tx.clone();
        let n = count.fetch_add(1, Ordering::SeqCst) + 1;
        async move {
            if n <= fail_opens {
                return Err(io::Error::other("refused"));
            }
            let (near, far) = tokio::io::duplex(64 * 1024);
            let _ = tx.send(Far::new(far));
            Ok(near)
        }
    }));
    Entry { addr, chans, opens }
}

impl Entry {
    async fn chan(&mut self) -> Far {
        within("a channel to open", self.chans.recv())
            .await
            .unwrap()
    }
}

/// A local UDP client of the listener.
struct Peer(UdpSocket);

impl Peer {
    async fn new() -> Self {
        Peer(UdpSocket::bind("127.0.0.1:0").await.unwrap())
    }

    fn src(&self) -> String {
        self.0.local_addr().unwrap().to_string()
    }

    async fn send(&self, to: SocketAddr, payload: &[u8]) {
        self.0.send_to(payload, to).await.unwrap();
    }

    async fn recv(&self) -> io::Result<(Vec<u8>, SocketAddr)> {
        let mut buf = [0u8; 2048];
        let (n, from) = self.0.recv_from(&mut buf).await?;
        Ok((buf[..n].to_vec(), from))
    }
}

#[tokio::test]
async fn listen_tags_requests_with_the_peer_and_returns_its_replies() {
    let mut entry = start_listen(Limits::default(), 0).await;
    let peer = Peer::new().await;
    peer.send(entry.addr, b"hi").await;
    let mut far = entry.chan().await;
    assert_eq!(far.packet().await, packet(&peer.src(), b"hi"));
    far.send(&peer.src(), b"yo").await;
    let (got, from) = within("the reply", peer.recv()).await.unwrap();
    assert_eq!((got.as_slice(), from), (&b"yo"[..], entry.addr));
}

/// A reply's source comes from the other end of the tunnel: one that names no peer that sent
/// to the listener is dropped, not resolved and sent to.
#[tokio::test]
async fn listen_drops_replies_for_sources_that_never_sent() {
    let mut entry = start_listen(Limits::default(), 0).await;
    let peer = Peer::new().await;
    let stranger = Peer::new().await;
    peer.send(entry.addr, b"hi").await;
    let mut far = entry.chan().await;
    far.packet().await;
    far.send(&stranger.src(), b"unasked").await;
    far.send(&peer.src(), b"yo").await;
    assert_eq!(within("the reply", peer.recv()).await.unwrap().0, b"yo");
    never("datagram to the stranger", stranger.recv()).await;
}

/// Go `rememberPeer`: with the table full, a new peer evicts the oldest.
#[tokio::test]
async fn listen_evicts_the_oldest_peer_beyond_max_conns() {
    let mut entry = start_listen(limits(1, Duration::from_secs(15)), 0).await;
    let (old, new) = (Peer::new().await, Peer::new().await);
    old.send(entry.addr, b"1").await;
    let mut far = entry.chan().await;
    far.packet().await;
    new.send(entry.addr, b"2").await;
    far.packet().await;
    far.send(&old.src(), b"to old").await;
    far.send(&new.src(), b"to new").await;
    assert_eq!(within("the reply", new.recv()).await.unwrap().0, b"to new");
    never("reply to the evicted peer", old.recv()).await;
}

/// Go `returnPeer`: a peer silent for longer than the deadline gets no replies.
#[tokio::test]
async fn listen_forgets_a_peer_after_the_deadline() {
    let mut entry = start_listen(limits(10, Duration::from_millis(200)), 0).await;
    let peer = Peer::new().await;
    peer.send(entry.addr, b"1").await;
    let mut far = entry.chan().await;
    far.packet().await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    far.send(&peer.src(), b"late").await;
    never("reply to an expired peer", peer.recv()).await;
}

/// The channel is reopened on the next datagram after it is lost.
#[tokio::test]
async fn listen_reopens_a_lost_channel() {
    let mut entry = start_listen(Limits::default(), 0).await;
    let peer = Peer::new().await;
    peer.send(entry.addr, b"first").await;
    let mut far = entry.chan().await;
    assert_eq!(far.packet().await.payload, b"first");
    drop(far);
    // A datagram sent before the listener notices the loss is dropped; keep sending until a new
    // channel opens.
    let mut far = within("a second channel", async {
        loop {
            peer.send(entry.addr, b"again").await;
            if let Ok(Some(far)) =
                tokio::time::timeout(Duration::from_millis(50), entry.chans.recv()).await
            {
                break far;
            }
        }
    })
    .await;
    assert_eq!(far.packet().await, packet(&peer.src(), b"again"));
    assert_eq!(entry.opens.load(Ordering::SeqCst), 2);
}

/// A failed open drops that datagram; the next one tries again.
#[tokio::test]
async fn listen_retries_a_failed_open() {
    let mut entry = start_listen(Limits::default(), 1).await;
    let peer = Peer::new().await;
    peer.send(entry.addr, b"dropped").await;
    peer.send(entry.addr, b"kept").await;
    let mut far = entry.chan().await;
    assert_eq!(far.packet().await, packet(&peer.src(), b"kept"));
    assert_eq!(entry.opens.load(Ordering::SeqCst), 2);
}
