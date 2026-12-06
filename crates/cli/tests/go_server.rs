//! The Rust client against the stock Go server (built from `upstream/chisel`, or taken from
//! `$CHISEL_GO_BIN`): the interop checks of the patched russh's client side (patches 5-7 in
//! `vendor/russh/CHISEL_PATCHES.md`), which used to live in `spikes/rust-client`.
//!
//! - patch 5 (client global request with a reply payload): a refused `config` reply surfaces the
//!   server's error text;
//! - patches 1, 5, 6 (banner, `config`, `chisel` channel open with extra data): a forward tunnel
//!   round-trips bytes through the Go server;
//! - patch 7 (server-opened `chisel` channels): a reverse tunnel served by the Go server.

mod common;

use common::{Proc, StartError, free_port, with_free_ports};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The Go chisel binary: `$CHISEL_GO_BIN`, else built once from `upstream/chisel`.
fn go_chisel() -> &'static PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        if let Some(bin) = std::env::var_os("CHISEL_GO_BIN") {
            return PathBuf::from(bin);
        }
        let module = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../upstream/chisel");
        // Under target/, rebuilt in place: a per-process file in the temporary directory left a
        // whole Go binary behind on every run (crs-v00g), and `cargo clean` removes this one.
        let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("chisel-go-interop");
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
    let mut args = vec!["--auth", "user:pass"];
    args.extend_from_slice(extra);
    common::start_server(go_chisel(), &args, &[])
}

fn start_rust_client(server_port: u16, remote: &str) -> Proc {
    let url = format!("http://127.0.0.1:{server_port}");
    Proc::start(
        env!("CARGO_BIN_EXE_chisel"),
        &["client", "--auth", "user:pass", &url, remote],
        &[],
    )
}

/// A Rust client through the Go server whose `remote` needs a port bound; ready once it reports
/// `Connected`. A lost port ends it before that: its own local listener ("Client cannot listen
/// on", client/client.go:170-173) or the server's reverse one ("Server cannot listen on",
/// server/server_handler.go:141-143, sent back as the config error).
fn connected_rust_client(server_port: u16, remote: &str) -> Result<Proc, StartError> {
    let url = format!("http://127.0.0.1:{server_port}");
    Proc::start_ready(
        env!("CARGO_BIN_EXE_chisel"),
        &["client", "--auth", "user:pass", &url, remote],
        &[],
        |client| client.logs().contains("Connected"),
        |log| log.contains("cannot listen on"),
    )
}

/// Checks the payload echoes back through `port` of a client from [`connected_rust_client`].
/// A forward tunnel's local listener is up *before* the session is, so connecting on the
/// listener alone would race the handshake and get a dropped connection; the client being
/// "Connected" is what proves the tunnel can carry bytes. The connect retry only covers a
/// reverse listener that the server opens a moment after the handshake.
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

/// The hazard (crs-y6w): the client must bind the local port the test picked, and another
/// process can take it first. The client then exits ("Client cannot listen on") and the test
/// waited 10 s for a "Connected" that never came. The helper must see the lost port.
#[test]
fn a_taken_local_port_is_reported_not_waited_on() {
    let (_server, port) = start_go_server(&[]);
    let decoy = TcpListener::bind("0.0.0.0:0").unwrap();
    let local = decoy.local_addr().unwrap().port();
    match connected_rust_client(port, &format!("{local}:127.0.0.1:9")) {
        Err(StartError::AddrInUse(_)) => {}
        Err(other) => panic!("expected an address-in-use failure, got {other:?}"),
        Ok(client) => panic!(
            "reported a connected client on port {local}, which another listener owns:\n{}",
            client.logs()
        ),
    }
}

#[test]
fn rust_client_roundtrips_through_go_server() {
    let (_server, port) = start_go_server(&[]);
    let echo = spawn_echo();
    let (_client, [local]) = with_free_ports(|[local]| {
        connected_rust_client(port, &format!("{local}:127.0.0.1:{echo}"))
    });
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
    let (_client, [reverse_port]) = with_free_ports(|[reverse]| {
        connected_rust_client(port, &format!("R:{reverse}:127.0.0.1:{echo}"))
    });
    assert_echoes_through(reverse_port, b"through reverse");
}
