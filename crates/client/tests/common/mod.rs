//! Helpers shared by the client's integration tests.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chisel_core::log::LogSink;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

/// How long a test waits for something that should happen at once.
pub const LONG: Duration = Duration::from_secs(10);

/// The lines a client or server logged, collected by [`capture`].
#[allow(dead_code)]
pub type Lines = Arc<Mutex<Vec<String>>>;

/// A log sink for a test, and the lines it collects.
#[allow(dead_code)]
pub fn capture() -> (LogSink, Lines) {
    let lines = Lines::default();
    let to = lines.clone();
    (
        LogSink::new(move |r| to.lock().unwrap().push(r.line())),
        lines,
    )
}

pub fn free_port() -> u16 {
    free_port_at("127.0.0.1")
}

/// A port nothing listens on at `host` (`127.0.0.1`, `[::1]`).
pub fn free_port_at(host: &str) -> u16 {
    std::net::TcpListener::bind((host.trim_matches(['[', ']']), 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A TCP echo server; returns its port.
pub async fn echo() -> u16 {
    echo_at("127.0.0.1").await.port()
}

/// A TCP echo server on `host` (`127.0.0.1`, `[::1]`); its address.
pub async fn echo_at(host: &str) -> std::net::SocketAddr {
    let listener = TcpListener::bind(format!("{host}:0")).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut conn, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = conn.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    addr
}

/// Bytes sent to the local `port` come back, within [`LONG`], through a tunnel to [`echo`].
pub async fn round_trips(port: u16) -> bool {
    const SENT: &[u8] = b"through the tunnel";
    let Ok(mut conn) = TcpStream::connect(("127.0.0.1", port)).await else {
        return false;
    };
    if conn.write_all(SENT).await.is_err() {
        return false;
    }
    let mut got = [0; SENT.len()];
    matches!(timeout(LONG, conn.read_exact(&mut got)).await, Ok(Ok(_))) && got == SENT
}

/// Log lines, collected by [`capture`].
pub type Lines = Arc<Mutex<Vec<String>>>;

/// A log sink that collects every line a handle logs.
pub fn capture() -> (LogSink, Lines) {
    let lines: Lines = Arc::default();
    let to = lines.clone();
    (
        LogSink::new(move |r| to.lock().unwrap().push(r.line())),
        lines,
    )
}

/// Whether a line containing `text` has been logged.
pub fn said(lines: &Lines, text: &str) -> bool {
    lines.lock().unwrap().iter().any(|l| l.contains(text))
}
