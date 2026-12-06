//! A TCP relay between a client and its server, which a test cuts to make the client
//! reconnect, or stops to make an outage. Included with `#[path]` by the tests that use it.

// Each test binary compiles its own copy and uses part of it.
#![allow(dead_code)]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use tokio::net::{TcpListener, TcpStream};
use tokio::task::{AbortHandle, JoinHandle};

pub struct Relay {
    /// Where clients connect.
    pub addr: SocketAddr,
    listener: JoinHandle<()>,
    conns: Arc<Mutex<Vec<AbortHandle>>>,
}

impl Relay {
    /// Listen on `at` (`127.0.0.1:0` for any free port) and relay each connection to `to`.
    pub async fn start(at: &str, to: SocketAddr) -> Relay {
        let listener = TcpListener::bind(at).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let conns: Arc<Mutex<Vec<AbortHandle>>> = Arc::default();
        let tracked = conns.clone();
        let listener = tokio::spawn(async move {
            while let Ok((mut down, _)) = listener.accept().await {
                let conn = tokio::spawn(async move {
                    if let Ok(mut up) = TcpStream::connect(to).await {
                        let _ = tokio::io::copy_bidirectional(&mut down, &mut up).await;
                    }
                });
                tracked.lock().unwrap().push(conn.abort_handle());
            }
        });
        Relay {
            addr,
            listener,
            conns,
        }
    }

    /// Drop every relayed connection; new ones are still relayed.
    pub fn cut(&self) {
        for conn in self.conns.lock().unwrap().drain(..) {
            conn.abort();
        }
    }

    /// Stop listening and drop every relayed connection; once this returns, nothing
    /// listens on [`Relay::addr`].
    pub async fn stop(&mut self) {
        self.listener.abort();
        let _ = (&mut self.listener).await;
        self.cut();
    }
}
