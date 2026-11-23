use std::net::TcpListener as StdListener;
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

fn free_port() -> u16 {
    StdListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn build_go_server() -> std::path::PathBuf {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = std::env::temp_dir().join("chisel-go-spike-bin");
    let st = Command::new("go")
        .args(["build", "-o"])
        .arg(&out)
        .arg(".")
        .current_dir(&root)
        .status()
        .expect("go build");
    assert!(st.success());
    out
}

#[tokio::test]
async fn rust_client_roundtrips_through_go_server() {
    let bin = build_go_server();
    let port = free_port();
    let _srv = Kill(
        Command::new(&bin)
            .args(["server", "--auth", "user:pass", "--port", &port.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    // echo server
    let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let echo_port = echo.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = echo.accept().await.unwrap();
            tokio::spawn(async move {
                let mut b = [0u8; 4096];
                while let Ok(n) = s.read(&mut b).await {
                    if n == 0 || s.write_all(&b[..n]).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    // wait for server
    for _ in 0..100 {
        if tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let payload = b"hello chisel from rust".to_vec();
    let got = spike_rust_client::connect_and_echo(
        &format!("ws://127.0.0.1:{port}/"),
        "user",
        "pass",
        &format!("127.0.0.1:{echo_port}"),
        &payload,
    )
    .await
    .expect("spike");
    assert_eq!(got, payload);
}

async fn start_go_server(extra: &[&str]) -> (Kill, u16) {
    let bin = build_go_server();
    let port = free_port();
    let srv = Kill(
        Command::new(&bin)
            .args(["server", "--auth", "user:pass", "--port", &port.to_string()])
            .args(extra)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    for _ in 0..100 {
        if tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    (srv, port)
}

/// The Go server refuses a reverse remote with an error message in the *failure*
/// reply payload (server_handler.go:105, `r.Reply(false, msg)`; `s.Errorf` prefixes
/// it with "server: "); the Rust client must surface that text.
#[tokio::test]
async fn rust_client_reads_config_error_text_from_go_server() {
    let (_srv, port) = start_go_server(&[]).await;
    let verdict = spike_rust_client::config_reply(
        &format!("ws://127.0.0.1:{port}/"),
        "user",
        "pass",
        "127.0.0.1:1",
        Some(free_port()),
    )
    .await
    .expect("config request");
    assert_eq!(
        verdict,
        Err("server: Reverse port forwarding not enabled on server".to_string())
    );
}

/// Reverse tunnel: the Go server listens and opens `chisel` channels *to the Rust
/// client*; the client must receive them with their extra data and dial it.
#[tokio::test]
async fn rust_client_serves_server_opened_chisel_channels() {
    let (_srv, port) = start_go_server(&["--reverse"]).await;
    let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let echo_port = echo.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = echo.accept().await.unwrap();
            tokio::spawn(async move {
                let mut b = [0u8; 4096];
                while let Ok(n) = s.read(&mut b).await {
                    if n == 0 || s.write_all(&b[..n]).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    let reverse_port = free_port();
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let url = format!("ws://127.0.0.1:{port}/");
    tokio::spawn(async move {
        let _ = spike_rust_client::serve_reverse(
            &url,
            "user",
            "pass",
            &format!("127.0.0.1:{echo_port}"),
            reverse_port,
            ready_tx,
        )
        .await;
    });
    ready_rx
        .await
        .unwrap()
        .expect("server accepted reverse config");
    let mut conn = None;
    for _ in 0..100 {
        if let Ok(c) = tokio::net::TcpStream::connect(("127.0.0.1", reverse_port)).await {
            conn = Some(c);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let mut conn = conn.expect("go server never listened on the reverse port");
    conn.write_all(b"through reverse").await.unwrap();
    let mut buf = [0u8; 15];
    tokio::time::timeout(Duration::from_secs(5), conn.read_exact(&mut buf))
        .await
        .expect("timed out waiting for echo")
        .expect("read failed");
    assert_eq!(&buf, b"through reverse");
}
