//! UDP flows over QUIC datagrams (decision 0008 §5, amendment 1): a flow is set up on a
//! stream (the exit decision and its answer), then its packets travel as unreliable QUIC
//! datagrams, `u32 flow id | bytes`. A [`FlowStream`] presents one flow as the byte stream
//! the existing UDP forwarding already speaks, one frame per datagram.
//!
//! Flow ids are chosen by the exit side and registered by the entry side. Either end of a
//! connection is an exit for the other's flows, so the client's ids have the top bit set and
//! the server's have it clear: the two sets share one router without colliding.

use std::collections::HashMap;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use bytes::{Buf, Bytes};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// The flow id's size on the wire.
pub const ID_LEN: usize = 4;

/// Datagrams queued for one flow before the newest are dropped (UDP's own answer to a
/// receiver that cannot keep up).
const FLOW_QUEUE: usize = 256;

/// The first flow id a client allocates; a server's start at 1.
const CLIENT_IDS: u32 = 1 << 31;

/// The datagram router of one attached connection.
#[derive(Clone)]
pub struct FlowMux {
    inner: Arc<Inner>,
}

struct Inner {
    conn: quinn::Connection,
    flows: Mutex<HashMap<u32, mpsc::Sender<Bytes>>>,
    next: AtomicU32,
    dropped: AtomicU64,
}

impl Inner {
    fn count_drop(&self) {
        self.dropped.fetch_add(1, Ordering::Relaxed);
    }

    fn remove(&self, id: u32) {
        self.flows.lock().unwrap().remove(&id);
    }
}

impl FlowMux {
    /// Starts routing the connection's incoming datagrams to the flows registered here.
    /// The router ends with the connection.
    pub fn start(conn: quinn::Connection) -> FlowMux {
        let first = match conn.side() {
            quinn::Side::Client => CLIENT_IDS | 1,
            quinn::Side::Server => 1,
        };
        let inner = Arc::new(Inner {
            conn,
            flows: Mutex::default(),
            next: AtomicU32::new(first),
            dropped: AtomicU64::new(0),
        });
        let router = inner.clone();
        tokio::spawn(async move {
            while let Ok(mut datagram) = router.conn.read_datagram().await {
                if datagram.len() < ID_LEN {
                    router.count_drop();
                    continue;
                }
                let id = u32::from_be_bytes(datagram[..ID_LEN].try_into().expect("4 bytes"));
                datagram.advance(ID_LEN);
                let tx = router.flows.lock().unwrap().get(&id).cloned();
                match tx {
                    Some(tx) if tx.try_send(datagram).is_ok() => {}
                    _ => router.count_drop(),
                }
            }
        });
        FlowMux { inner }
    }

    /// Datagrams dropped because they were too big for the path, or had no flow to go to.
    pub fn dropped(&self) -> u64 {
        self.inner.dropped.load(Ordering::Relaxed)
    }

    /// Registers a flow under a fresh id (the exit side allocates) and returns it.
    pub fn register_new(&self) -> (u32, FlowStream) {
        let id = self.inner.next.fetch_add(1, Ordering::Relaxed);
        (id, self.register(id))
    }

    /// Registers a flow under the id the exit side chose.
    pub fn register(&self, id: u32) -> FlowStream {
        let (tx, rx) = mpsc::channel(FLOW_QUEUE);
        self.inner.flows.lock().unwrap().insert(id, tx);
        FlowStream {
            rx,
            id,
            inner: self.inner.clone(),
            pending: Bytes::new(),
            setup: None,
        }
    }
}

/// One flow as a byte stream: each write is one datagram, each datagram is read in turn.
/// Too big for the path, a write is dropped and counted, as an IP path would (0008 §8).
pub struct FlowStream {
    rx: mpsc::Receiver<Bytes>,
    id: u32,
    inner: Arc<Inner>,
    /// The unread rest of a datagram bigger than the reader's buffer.
    pending: Bytes,
    setup: Option<(quinn::SendStream, JoinHandle<()>)>,
}

impl FlowStream {
    /// Ties the flow's end to its setup stream: when `send` is dropped the peer sees the
    /// flow end, and when the peer ends its half the flow ends here.
    pub fn bind_setup(&mut self, send: quinn::SendStream, mut recv: quinn::RecvStream) {
        let inner = self.inner.clone();
        let id = self.id;
        let watch = tokio::spawn(async move {
            let mut scratch = [0u8; 64];
            while let Ok(Some(_)) = recv.read(&mut scratch).await {}
            inner.remove(id);
        });
        self.setup = Some((send, watch));
    }
}

impl Drop for FlowStream {
    fn drop(&mut self) {
        self.inner.remove(self.id);
        if let Some((mut send, watch)) = self.setup.take() {
            watch.abort();
            let _ = send.reset(quinn::VarInt::from_u32(0));
        }
    }
}

impl AsyncRead for FlowStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.pending.is_empty() {
            match self.rx.poll_recv(cx) {
                Poll::Ready(Some(datagram)) => self.pending = datagram,
                // The flow ended: end of stream.
                Poll::Ready(None) => return Poll::Ready(Ok(())),
                Poll::Pending => return Poll::Pending,
            }
        }
        let n = self.pending.len().min(buf.remaining());
        buf.put_slice(&self.pending[..n]);
        self.pending.advance(n);
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for FlowStream {
    fn poll_write(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let Some(max) = self.inner.conn.max_datagram_size() else {
            return Poll::Ready(Err(io::Error::other("quic datagrams are not available")));
        };
        if ID_LEN + buf.len() > max {
            self.inner.count_drop();
            return Poll::Ready(Ok(buf.len()));
        }
        let mut datagram = Vec::with_capacity(ID_LEN + buf.len());
        datagram.extend_from_slice(&self.id.to_be_bytes());
        datagram.extend_from_slice(buf);
        match self.inner.conn.send_datagram(datagram.into()) {
            Ok(()) => Poll::Ready(Ok(buf.len())),
            Err(e) => Poll::Ready(Err(io::Error::other(e))),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if let Some((send, _)) = self.setup.as_mut() {
            let _ = send.finish();
        }
        Poll::Ready(Ok(()))
    }
}

impl std::fmt::Debug for FlowMux {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FlowMux")
            .field("dropped", &self.dropped())
            .finish_non_exhaustive()
    }
}
