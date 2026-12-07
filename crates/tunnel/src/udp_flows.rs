//! UDP over one channel per peer, in the `vpn-udp@D` framing (decision 0007 §2.3): each
//! datagram is a `uint16` big-endian length, then the payload. Decision 0011 §4 carries a
//! `/udp` mapping's datagrams the same way, so a flow is one peer's, and there is no source
//! address on the channel.
//!
//! [`serve_peers`] is the entry: it reads a UDP socket and gives each peer its own channel.
//! [`serve_connected`] is the exit: it relays one channel to a socket connected to its
//! destination.

use std::collections::HashMap;
use std::future::Future;
use std::io::{self, ErrorKind};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};

use chisel_core::vpn::{Datagram, DatagramReader, encode_datagram};
use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::UdpSocket;
use tokio::sync::{Notify, mpsc};

use crate::udp::Limits;

/// Datagrams waiting for a flow's channel, and replies waiting for the entry's socket or the
/// exit's channel; beyond this they are dropped, never waited for (0007 §5).
const QUEUE: usize = 64;

/// What a flow carried, for its closing log line.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    /// Datagrams from the channel sent to the destination.
    pub sent: u64,
    /// Datagrams from the destination written to the channel.
    pub received: u64,
    /// Datagrams dropped: oversized, refused by the destination, or a full queue.
    pub dropped: u64,
}

/// Serve one channel through `socket`, already connected to the flow's destination, until
/// either end stops or no datagram has passed for `limits.deadline`; what it carried. A
/// datagram over `limits.max_size` is dropped, as is a reply when the channel's queue is full,
/// or one the destination refuses.
pub async fn serve_connected<S>(stream: S, socket: UdpSocket, limits: Limits) -> Counts
where
    S: AsyncRead + AsyncWrite,
{
    let (mut r, mut w) = tokio::io::split(stream);
    let (sent, received, dropped) = (AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0));
    let count = |n: &AtomicU64| n.fetch_add(1, Ordering::Relaxed);
    let activity = Notify::new();
    let (queue, mut queued) = mpsc::channel::<Vec<u8>>(QUEUE);
    let from_channel = async {
        let mut reader = DatagramReader::new(limits.max_size);
        let mut buf = vec![0u8; 16 * 1024];
        while let Ok(n @ 1..) = r.read(&mut buf).await {
            reader.push(&buf[..n]);
            while let Some(datagram) = reader.next_datagram() {
                activity.notify_one();
                match datagram {
                    Datagram::Data(payload) if socket.send(&payload).await.is_ok() => count(&sent),
                    _ => count(&dropped),
                };
            }
        }
    };
    let from_destination = async {
        let mut buf = vec![0u8; limits.max_size.min(usize::from(u16::MAX))];
        loop {
            match socket.recv(&mut buf).await {
                Ok(n) => {
                    activity.notify_one();
                    let mut frame = Vec::with_capacity(2 + n);
                    encode_datagram(&buf[..n], &mut frame);
                    match queue.try_send(frame) {
                        Ok(()) => count(&received),
                        Err(_) => count(&dropped),
                    };
                }
                // The destination's ICMP errors, reported on a connected socket.
                Err(e)
                    if matches!(
                        e.kind(),
                        ErrorKind::ConnectionRefused | ErrorKind::ConnectionReset
                    ) => {}
                Err(_) => break,
            }
        }
    };
    let to_channel = async {
        while let Some(frame) = queued.recv().await {
            if w.write_all(&frame).await.is_err() {
                break;
            }
        }
    };
    let idle = async {
        while tokio::time::timeout(limits.deadline, activity.notified())
            .await
            .is_ok()
        {}
    };
    tokio::select! {
        _ = from_channel => {}
        _ = from_destination => {}
        _ = to_channel => {}
        _ = idle => {}
    }
    let _ = w.shutdown().await;
    Counts {
        sent: sent.into_inner(),
        received: received.into_inner(),
        dropped: dropped.into_inner(),
    }
}

/// Read `socket` and give each peer that sends to it a channel from `open`, opened at its
/// first datagram and again if it ends; the channel's datagrams go back to that peer. A peer's
/// flow ends when `limits.deadline` passes with no datagram either way. At most
/// `limits.max_conns` flows are open, and a datagram for a flow that is not open then, or
/// for one with a full queue, is dropped. Runs until the socket fails; every flow lives in this
/// future, so dropping it closes them all.
pub async fn serve_peers<S, F, Fut>(socket: UdpSocket, limits: Limits, open: F) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite,
    F: Fn() -> Fut,
    Fut: Future<Output = io::Result<S>>,
{
    let mut peers: HashMap<SocketAddr, mpsc::Sender<Vec<u8>>> = HashMap::new();
    let mut flows = FuturesUnordered::new();
    let mut buf = vec![0u8; limits.max_size.min(usize::from(u16::MAX))];
    loop {
        let (n, peer) = tokio::select! {
            received = socket.recv_from(&mut buf) => match received {
                Ok(received) => received,
                // A datagram we sent bounced; the socket is not connected.
                Err(e) if matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::ConnectionReset) => continue,
                Err(e) => return Err(e),
            },
            Some(()) = flows.next(), if !flows.is_empty() => continue,
        };
        let datagram = buf[..n].to_vec();
        let queued = match peers.get(&peer) {
            Some(queue) => queue.try_send(datagram),
            None => Err(mpsc::error::TrySendError::Closed(datagram)),
        };
        let Err(mpsc::error::TrySendError::Closed(datagram)) = queued else {
            continue;
        };
        // A flow that ended leaves its closed queue behind; drop those before counting.
        peers.retain(|_, queue| !queue.is_closed());
        if peers.len() >= limits.max_conns {
            continue;
        }
        let (queue, datagrams) = mpsc::channel(QUEUE);
        let _ = queue.try_send(datagram);
        peers.insert(peer, queue);
        flows.push(flow(&socket, peer, datagrams, limits, open()));
    }
}

/// One peer's flow: its datagrams to the channel `opening` gives, and the channel's back to
/// the peer, until it is idle for the deadline or either end stops.
async fn flow<S>(
    socket: &UdpSocket,
    peer: SocketAddr,
    mut datagrams: mpsc::Receiver<Vec<u8>>,
    limits: Limits,
    opening: impl Future<Output = io::Result<S>>,
) where
    S: AsyncRead + AsyncWrite,
{
    let Ok(stream) = opening.await else { return };
    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut replies = DatagramReader::new(limits.max_size);
    let mut buf = vec![0u8; 16 * 1024];
    let mut frame = Vec::new();
    loop {
        tokio::select! {
            datagram = datagrams.recv() => {
                let Some(datagram) = datagram else { break };
                frame.clear();
                encode_datagram(&datagram, &mut frame);
                if writer.write_all(&frame).await.is_err() {
                    break;
                }
            }
            read = reader.read(&mut buf) => match read {
                Ok(n @ 1..) => {
                    replies.push(&buf[..n]);
                    while let Some(reply) = replies.next_datagram() {
                        if let Datagram::Data(payload) = reply {
                            let _ = socket.send_to(&payload, peer).await;
                        }
                    }
                }
                _ => break,
            },
            () = tokio::time::sleep(limits.deadline) => break,
        }
    }
    let _ = writer.shutdown().await;
}
