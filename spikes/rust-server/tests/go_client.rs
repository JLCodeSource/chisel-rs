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

async fn spawn_echo() -> std::net::SocketAddr {
    let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = echo.local_addr().unwrap();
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
    addr
}

/// Stock Go chisel client -> Rust russh server -> echo server; bytes round-trip.
#[tokio::test]
async fn go_client_forwards_through_rust_server_to_echo() {
    let client_bin =
        std::env::var("CHISEL_CLIENT_BIN").expect("set CHISEL_CLIENT_BIN to the Go chisel binary");

    let echo_addr = spawn_echo().await;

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
    let echo_addr = spawn_echo().await;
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

/// Spawn the Go client with piped stderr; returns the child and a channel of its stderr lines.
fn spawn_client_with_stderr(args: &[String]) -> (Kill, std::sync::mpsc::Receiver<String>) {
    use std::io::{BufRead, BufReader};
    let client_bin = std::env::var("CHISEL_CLIENT_BIN").expect("set CHISEL_CLIENT_BIN");
    let mut child = Command::new(client_bin)
        .arg("client")
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = child.stderr.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    (Kill(child), rx)
}

/// The Rust server must be able to refuse the `config` global request with an
/// error message, which the stock Go client prints (server_handler.go:105,
/// client_connect.go:135-137). Reverse is not enabled on this server.
#[tokio::test]
async fn go_client_receives_config_error_text_from_rust_server() {
    let srv = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let srv_port = srv.local_addr().unwrap().port();
    tokio::spawn(spike_rust_server::serve(srv));
    let reverse = free_port().await;
    let (_client, lines) = spawn_client_with_stderr(&[
        "--max-retry-count".into(),
        "0".into(),
        format!("127.0.0.1:{srv_port}"),
        format!("R:127.0.0.1:{reverse}:127.0.0.1:1"),
    ]);
    let seen = tokio::task::spawn_blocking(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        let mut all = Vec::new();
        while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
            match lines.recv_timeout(left) {
                Ok(l) => {
                    if l.contains("Reverse port forwarding not enabled on server") {
                        return Ok(l);
                    }
                    all.push(l);
                }
                Err(_) => break,
            }
        }
        Err(all)
    })
    .await
    .unwrap();
    assert!(
        seen.is_ok(),
        "Go client never reported the server's config error; stderr was: {:#?}",
        seen.unwrap_err()
    );
}

/// Go's tunnel keepalive sends the `ping` global request and expects `pong`
/// (tunnel.go:215-224, tunnel_out_ssh.go:21). The Rust server must see them.
#[tokio::test]
async fn go_client_keepalive_pings_reach_rust_server() {
    use std::sync::atomic::Ordering;
    let echo_addr = spawn_echo().await;
    let srv = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let srv_port = srv.local_addr().unwrap().port();
    let stats = std::sync::Arc::new(spike_rust_server::Stats::default());
    tokio::spawn(spike_rust_server::serve_with_stats(srv, stats.clone()));
    let local = free_port().await;
    let (_client, _lines) = spawn_client_with_stderr(&[
        "--keepalive".into(),
        "200ms".into(),
        format!("127.0.0.1:{srv_port}"),
        format!("127.0.0.1:{local}:{echo_addr}"),
    ]);
    for _ in 0..50 {
        if stats.pings.load(Ordering::SeqCst) >= 2 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!(
        "Rust server answered {} pings in 5s, expected >= 2",
        stats.pings.load(Ordering::SeqCst)
    );
}

/// Reverse tunnel: the stock Go client asks the Rust server to listen on
/// `R:` and the server must open `chisel` channels *to the client*
/// (server-initiated custom channel), which the Go client dials to the echo server.
#[tokio::test]
async fn rust_server_opens_chisel_channels_to_go_client_for_reverse_remote() {
    let echo_addr = spawn_echo().await;
    let srv = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let srv_port = srv.local_addr().unwrap().port();
    tokio::spawn(spike_rust_server::serve_reverse(srv));
    let reverse = free_port().await;
    let (_client, _lines) = spawn_client_with_stderr(&[
        format!("127.0.0.1:{srv_port}"),
        format!("R:127.0.0.1:{reverse}:{echo_addr}"),
    ]);
    let mut conn = None;
    for _ in 0..100 {
        if let Ok(c) = TcpStream::connect(("127.0.0.1", reverse)).await {
            conn = Some(c);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let mut conn = conn.expect("rust server never listened on the reverse remote");
    conn.write_all(b"reverse hello").await.unwrap();
    let mut buf = [0u8; 13];
    tokio::time::timeout(Duration::from_secs(5), conn.read_exact(&mut buf))
        .await
        .expect("timed out waiting for echo through reverse tunnel")
        .expect("read failed");
    assert_eq!(&buf, b"reverse hello");
}
