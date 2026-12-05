//! Helpers shared by the client's integration tests.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

/// How long a test waits for something that should happen at once.
pub const LONG: Duration = Duration::from_secs(10);

pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A TCP echo server; returns its port.
pub async fn echo() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut conn, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = conn.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    port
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
