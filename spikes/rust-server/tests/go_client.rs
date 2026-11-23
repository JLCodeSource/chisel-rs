use std::process::{Command, Stdio};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

struct Kill(std::process::Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Stock Go chisel client -> Rust russh server -> echo server; bytes round-trip.
#[tokio::test]
async fn go_client_forwards_through_rust_server_to_echo() {
    let client_bin =
        std::env::var("CHISEL_CLIENT_BIN").expect("set CHISEL_CLIENT_BIN to the Go chisel binary");

    let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let echo_addr = echo.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = echo.accept().await.unwrap();
            tokio::spawn(async move {
                let mut b = [0u8; 1024];
                while let Ok(n) = s.read(&mut b).await {
                    if n == 0 || s.write_all(&b[..n]).await.is_err() {
                        break;
                    }
                }
            });
        }
    });

    let srv = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let srv_port = srv.local_addr().unwrap().port();
    tokio::spawn(spike_rust_server::serve(srv));

    let local = free_port().await;
    let _client = Kill(
        Command::new(client_bin)
            .args([
                "client",
                &format!("127.0.0.1:{srv_port}"),
                &format!("127.0.0.1:{local}:{echo_addr}"),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );

    let mut conn = None;
    for _ in 0..100 {
        if let Ok(c) = TcpStream::connect(("127.0.0.1", local)).await {
            conn = Some(c);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let mut conn = conn.expect("go client never opened its local listener");
    conn.write_all(b"hello chisel").await.unwrap();
    let mut buf = [0u8; 12];
    tokio::time::timeout(Duration::from_secs(5), conn.read_exact(&mut buf))
        .await
        .expect("timed out waiting for echo")
        .expect("read failed (tunnel not established)");
    assert_eq!(&buf, b"hello chisel");
}

/// Runs the Go client against `serve_with_auth(user:pass)` using `client_auth`; true if bytes echo.
async fn echoes_with_auth(server_auth: (&str, &str), client_auth: &str) -> bool {
    let client_bin = std::env::var("CHISEL_CLIENT_BIN").expect("set CHISEL_CLIENT_BIN");
    let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let echo_addr = echo.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = echo.accept().await.unwrap();
            tokio::spawn(async move {
                let mut b = [0u8; 1024];
                while let Ok(n) = s.read(&mut b).await {
                    if n == 0 || s.write_all(&b[..n]).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    let srv = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let srv_port = srv.local_addr().unwrap().port();
    let (u, p) = (server_auth.0.to_string(), server_auth.1.to_string());
    tokio::spawn(async move { spike_rust_server::serve_with_auth(srv, &u, &p).await });
    let local = free_port().await;
    let _client = Kill(
        Command::new(client_bin)
            .args(["client", "--auth", client_auth])
            .args([
                &format!("127.0.0.1:{srv_port}"),
                &format!("127.0.0.1:{local}:{echo_addr}"),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    for _ in 0..30 {
        if let Ok(mut c) = TcpStream::connect(("127.0.0.1", local)).await {
            if c.write_all(b"ping").await.is_err() {
                return false;
            }
            let mut buf = [0u8; 4];
            return matches!(
                tokio::time::timeout(Duration::from_secs(2), c.read_exact(&mut buf)).await,
                Ok(Ok(_))
            ) && &buf == b"ping";
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

#[tokio::test]
async fn correct_password_is_accepted() {
    assert!(echoes_with_auth(("spike", "secret"), "spike:secret").await);
}

#[tokio::test]
async fn wrong_password_is_rejected() {
    assert!(!echoes_with_auth(("spike", "secret"), "spike:wrong").await);
}
