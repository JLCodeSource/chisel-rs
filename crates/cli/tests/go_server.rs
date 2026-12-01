//! The Rust client against the stock Go server (built from `upstream/chisel`, or taken from
//! `$CHISEL_GO_BIN`): the interop checks of the patched russh's client side (patches 5-7 in
//! `vendor/russh/CHISEL_PATCHES.md`), which used to live in `spikes/rust-client`.
//!
//! - patch 5 (client global request with a reply payload): a refused `config` reply surfaces the
//!   server's error text;
//! - patches 1, 5, 6 (banner, `config`, `chisel` channel open with extra data): a forward tunnel
//!   round-trips bytes through the Go server;
//! - patch 7 (server-opened `chisel` channels): a reverse tunnel served by the Go server.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// The Go chisel binary: `$CHISEL_GO_BIN`, else built once from `upstream/chisel`.
fn go_chisel() -> &'static PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        if let Some(bin) = std::env::var_os("CHISEL_GO_BIN") {
            return PathBuf::from(bin);
        }
        let module = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../upstream/chisel");
        let out = std::env::temp_dir().join(format!("chisel-go-interop-{}", std::process::id()));
        let status = Command::new("go")
            .args(["build", "-o"])
            .arg(&out)
            .arg(".")
            .current_dir(module)
            .status()
            .expect("run `go build` (or set CHISEL_GO_BIN)");
        assert!(status.success(), "go build of upstream/chisel failed");
        out
    })
}

/// A running chisel whose stderr is collected on a background thread; killed on drop.
struct Proc {
    child: Child,
    log: Arc<Mutex<String>>,
}

impl Proc {
    fn start(bin: impl AsRef<std::ffi::OsStr>, args: &[&str]) -> Self {
        let mut child = Command::new(bin)
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run chisel");
        let log = Arc::new(Mutex::new(String::new()));
        let sink = Arc::clone(&log);
        let stderr = child.stderr.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let mut log = sink.lock().unwrap();
                log.push_str(&line);
                log.push('\n');
            }
        });
        Proc { child, log }
    }

    fn logs(&self) -> String {
        self.log.lock().unwrap().clone()
    }

    fn wait_log(&self, needle: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if self.logs().contains(needle) {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("no {needle:?} within 10s:\n{}", self.logs());
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn wait_for_port(port: u16) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(Instant::now() < deadline, "port {port} never opened");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// An echo server on a free port.
fn spawn_echo() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut buf = [0u8; 4096];
                while let Ok(n) = stream.read(&mut buf) {
                    if n == 0 || stream.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            });
        }
    });
    port
}

fn start_go_server(extra: &[&str]) -> (Proc, u16) {
    let port = free_port();
    let port_arg = port.to_string();
    let mut args = vec!["server", "--auth", "user:pass", "--port", &port_arg];
    args.extend_from_slice(extra);
    let server = Proc::start(go_chisel(), &args);
    wait_for_port(port);
    (server, port)
}

fn start_rust_client(server_port: u16, remote: &str) -> Proc {
    let url = format!("http://127.0.0.1:{server_port}");
    Proc::start(
        env!("CARGO_BIN_EXE_chisel"),
        &["client", "--auth", "user:pass", &url, remote],
    )
}

/// Connects to `port` (retrying while the tunnel comes up) and checks the payload echoes back.
fn assert_echoes_through(port: u16, payload: &[u8]) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut conn = loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(conn) => break conn,
            Err(e) => {
                assert!(Instant::now() < deadline, "port {port} never opened: {e}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    };
    conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    conn.write_all(payload).unwrap();
    let mut got = vec![0u8; payload.len()];
    conn.read_exact(&mut got).expect("echo through the tunnel");
    assert_eq!(got, payload);
}

#[test]
fn rust_client_roundtrips_through_go_server() {
    let (_server, port) = start_go_server(&[]);
    let echo = spawn_echo();
    let local = free_port();
    let _client = start_rust_client(port, &format!("{local}:127.0.0.1:{echo}"));
    assert_echoes_through(local, b"hello chisel from rust");
}

/// The Go server refuses a reverse remote with the error text in the *failure* reply payload
/// (`server_handler.go`, `r.Reply(false, msg)`); the Rust client must surface that text.
#[test]
fn rust_client_reads_config_error_text_from_go_server() {
    let (_server, port) = start_go_server(&[]);
    let client = start_rust_client(port, &format!("R:{}:127.0.0.1:1", free_port()));
    client.wait_log("Reverse port forwarding not enabled on server");
}

/// Reverse tunnel: the Go server listens and opens `chisel` channels *to the Rust client*, which
/// must receive them with their extra data and dial it.
#[test]
fn rust_client_serves_server_opened_chisel_channels() {
    let (_server, port) = start_go_server(&["--reverse"]);
    let echo = spawn_echo();
    let reverse_port = free_port();
    let _client = start_rust_client(port, &format!("R:{reverse_port}:127.0.0.1:{echo}"));
    assert_echoes_through(reverse_port, b"through reverse");
}
