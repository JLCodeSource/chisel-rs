//! A `stdio:` remote with `--quic` (crs-3c3m): its one connection is this process's stdin and
//! stdout, opened as soon as the client connects, so it has to wait for QUIC to attach.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::time::Duration;

mod common;
use common::start_server;

const CHISEL: &str = env!("CARGO_BIN_EXE_chisel");
const EXTENDED: [&str; 2] = ["--extended", "--quic"];

/// A TCP echo server on loopback; its port.
fn echo() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut &conn, &mut &conn);
            });
        }
    });
    port
}

#[test]
fn a_stdio_remote_goes_over_quic() {
    let target = echo();
    let mut args = vec!["--extension-domain", "chisel.test", "-v"];
    args.extend(EXTENDED);
    let (server, port) = start_server(CHISEL, &args, &[]);
    let mut client = Command::new(CHISEL)
        .arg("client")
        .args(EXTENDED)
        .args(["--extension-domain", "chisel.test"])
        .arg(format!("http://127.0.0.1:{port}"))
        .arg(format!("stdio:127.0.0.1:{target}"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("run chisel");
    let mut stdin = client.stdin.take().unwrap();
    stdin.write_all(b"over stdio").unwrap();
    let mut stdout = client.stdout.take().unwrap();
    let (answer, answered) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut got = [0u8; 10];
        let read = stdout.read_exact(&mut got);
        let _ = answer.send(read.map(|()| got));
    });
    let got = answered.recv_timeout(Duration::from_secs(10));
    let _ = client.kill();
    let _ = client.wait();
    assert_eq!(&got.expect("an answer in time").unwrap(), b"over stdio");
    server.wait_log(&format!("QUIC stream to 127.0.0.1:{target}"));
}
