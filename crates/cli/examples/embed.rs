//! Embed a chisel server and client in one program and send bytes through the tunnel.
//!
//! ```sh
//! cargo run -p chisel-rs --example embed
//! ```
//!
//! The server listens on a free port with one user; the client logs in, forwards a local port
//! to an echo service through the tunnel, and both shut down cleanly. CI runs this example.

use std::error::Error;
use std::time::Duration;

use chisel_rs::{client, server};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    // Something to tunnel to: an echo service that answers one connection.
    let echo = TcpListener::bind("127.0.0.1:0").await?;
    let echo_addr = echo.local_addr()?;
    tokio::spawn(async move {
        if let Ok((mut conn, _)) = echo.accept().await {
            let (mut read, mut write) = conn.split();
            let _ = tokio::io::copy(&mut read, &mut write).await;
        }
    });

    // The server: Go's server.NewServer + Start, with a user added at run time.
    let mut config = server::Config::default();
    config.key_seed = "embed-example".into();
    let server = server::Server::new(config)?;
    server.start("127.0.0.1", "0").await?;
    let server_addr = server.local_addr().expect("started");
    server.add_user(
        "me",
        "secret",
        &[&format!("^{}$", regex_escape(&echo_addr.to_string()))],
    )?;
    println!(
        "server on {server_addr}, fingerprint {}",
        server.fingerprint()
    );

    // The client: Go's client.NewClient + Start + Ready, forwarding a local port to the echo.
    let local = std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port();
    let mut config = client::Config::default();
    config.server = format!("http://{server_addr}");
    config.fingerprint = server.fingerprint().to_owned();
    config.auth = "me:secret".into();
    config.remotes = vec![format!("127.0.0.1:{local}:{echo_addr}")];
    let client = client::Client::new(config)?;
    client.start().await?;
    if !timeout(Duration::from_secs(10), client.ready()).await? {
        return Err("the client stopped before connecting".into());
    }

    let mut conn = TcpStream::connect(("127.0.0.1", local)).await?;
    conn.write_all(b"hello through chisel").await?;
    let mut reply = [0; 20];
    timeout(Duration::from_secs(10), conn.read_exact(&mut reply)).await??;
    println!("echoed: {}", String::from_utf8_lossy(&reply));
    assert_eq!(&reply, b"hello through chisel");

    // Go's Close + Wait, and the graceful stop of StartContext's cancelled context.
    client.close();
    client.wait().await?;
    server.shutdown();
    server.wait().await?;
    Ok(())
}

/// Escape the regex metacharacters an address can hold (`.` and `[`/`]` for IPv6).
fn regex_escape(s: &str) -> String {
    s.chars()
        .flat_map(|c| match c {
            '.' | '[' | ']' => vec!['\\', c],
            c => vec![c],
        })
        .collect()
}
