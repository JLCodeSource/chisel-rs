//! UDP flows over QUIC datagrams (decision 0008 §5, amendment 1): a flow is set up on a
//! stream (the exit decision and its answer), then its packets travel as unreliable QUIC
//! datagrams, `u32 flow id | bytes`. A [`FlowStream`] presents one flow as the byte stream
//! the existing UDP forwarding already speaks, one frame per datagram.

use std::collections::HashMap;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicU32, AtomicU64};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use bytes::Bytes;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::mpsc;

/// The flow id's size on the wire.
pub const ID_LEN: usize = 4;

/// The datagram router of one attached connection.
#[derive(Clone)]
pub struct FlowMux {
    _inner: Arc<Inner>,
}

struct Inner {
    _conn: quinn::Connection,
    _flows: Mutex<HashMap<u32, mpsc::Sender<Bytes>>>,
    _next: AtomicU32,
    _dropped: AtomicU64,
}

impl FlowMux {
    /// Starts routing the connection's incoming datagrams to the flows registered here.
    pub fn start(conn: quinn::Connection) -> FlowMux {
        FlowMux {
            _inner: Arc::new(Inner {
                _conn: conn,
                _flows: Mutex::default(),
                _next: AtomicU32::new(1),
                _dropped: AtomicU64::new(0),
            }),
        }
    }

    /// Datagrams dropped because they were too big for the path, or had no flow.
    pub fn dropped(&self) -> u64 {
        0
    }

    /// Registers a flow under a fresh id (the exit side allocates) and returns it.
    pub fn register_new(&self) -> (u32, FlowStream) {
        unimplemented!()
    }

    /// Registers a flow under the id the exit side chose.
    pub fn register(&self, _id: u32) -> FlowStream {
        unimplemented!()
    }
}

/// One flow as a byte stream: each write is one datagram, each datagram is read in turn.
/// Too big for the path, a write is dropped and counted, as an IP path would (0008 §8).
pub struct FlowStream {
    _rx: mpsc::Receiver<Bytes>,
}

impl FlowStream {
    /// Ties the flow's end to its setup stream: when `send` is dropped the peer sees the
    /// flow end, and when the peer ends its half the flow ends here.
    pub fn bind_setup(&mut self, _send: quinn::SendStream, _recv: quinn::RecvStream) {
        unimplemented!()
    }
}

impl AsyncRead for FlowStream {
    fn poll_read(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        _buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        unimplemented!()
    }
}

impl AsyncWrite for FlowStream {
    fn poll_write(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        _buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        unimplemented!()
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        unimplemented!()
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        unimplemented!()
    }
}
