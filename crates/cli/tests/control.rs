//! Decision 0011 §8: `chisel client --control <path>` serves the mapping operations as
//! newline-delimited JSON on a Unix socket, and `chisel mapping --control <path>` drives it.
#![cfg(unix)]

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use chisel_test_keys::{self as test_keys, TempFile};
use common::{Proc, TempDir};

const BIN: &str = env!("CARGO_BIN_EXE_chisel");
const DOMAIN: &str = "jlcodesource.github.io";

fn chisel(args: &[&str]) -> Output {
    Command::new(BIN).args(args).output().expect("run chisel")
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// A TCP echo server on loopback; returns its port.
fn echo() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for conn in listener.incoming().map_while(Result::ok) {
            std::thread::spawn(move || {
                let mut r = conn.try_clone().unwrap();
                let mut w = conn;
                let _ = std::io::copy(&mut r, &mut w);
            });
        }
    });
    port
}

fn round_trip(port: u16) {
    let mut conn = TcpStream::connect(("127.0.0.1", port)).unwrap();
    conn.set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    conn.write_all(b"ping").unwrap();
    let mut buf = [0; 4];
    conn.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"ping");
}

fn free(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// An extended server, and a client with a key and a control socket, connected. The key's
/// identity may bind reverse mappings on loopback ports 1024 and up, and forward to loopback.
struct Setup {
    _server: Proc,
    client: Proc,
    socket: PathBuf,
    _dir: TempDir,
    _files: [TempFile; 2],
}

fn setup(tag: &str) -> Setup {
    let key = test_keys::ed25519();
    let ids = serde_json::json!({ "alice": {
        "keys": [key.public_key().to_openssh().unwrap()],
        "mappings": {
            "max": 8,
            "forward": [{"to": "127.0.0.0/8", "ports": "1024-65535"}],
            "reverse": [{"bind": "127.0.0.1", "ports": "1024-65535"}]
        }
    }});
    let ids = TempFile::new("identities.json", &ids.to_string());
    let key = TempFile::new("id_ed25519", &test_keys::openssh(&key));
    let (server, port) = common::start_server(
        BIN,
        &[
            "--extended",
            "--extension-domain",
            DOMAIN,
            "--identities",
            ids.path(),
        ],
        &[],
    );
    let dir = TempDir::new(tag);
    let socket = dir.join("control.sock");
    let url = format!("http://127.0.0.1:{port}");
    let client = Proc::start(
        BIN,
        &[
            "client",
            "--extended",
            "--extension-domain",
            DOMAIN,
            "--identity",
            key.path(),
            "--control",
            socket.to_str().unwrap(),
            &url,
        ],
        &[],
    );
    client.wait_log("Connected");
    Setup {
        _server: server,
        client,
        socket,
        _dir: dir,
        _files: [ids, key],
    }
}

fn mapping(socket: &Path, args: &[&str]) -> Output {
    let mut all = vec!["mapping", "--control", socket.to_str().unwrap()];
    all.extend_from_slice(args);
    chisel(&all)
}

/// `mapping add <args> <remote>` on a free port: `remote` is the remote for a port, and the
/// add is repeated on another while the port is taken (crs-9ijd). The output and the port.
fn add_on_free_port(socket: &Path, args: &[&str], remote: impl Fn(u16) -> String) -> (Output, u16) {
    common::with_bindable_port(common::free_port, |port| {
        let mut all = vec!["add"];
        all.extend_from_slice(args);
        let remote = remote(port);
        all.push(&remote);
        mapping(socket, &all)
    })
}

/// Sends one JSON line on the control socket and returns the reply line, parsed.
fn ask(socket: &Path, line: &str) -> serde_json::Value {
    let mut conn = UnixStream::connect(socket).unwrap();
    conn.set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    conn.write_all(line.as_bytes()).unwrap();
    conn.write_all(b"\n").unwrap();
    let mut reply = String::new();
    BufReader::new(conn).read_line(&mut reply).unwrap();
    serde_json::from_str(&reply).unwrap_or_else(|e| panic!("{e}: {reply:?}"))
}

#[test]
fn control_needs_extended() {
    let o = chisel(&[
        "client",
        "--control",
        "x.sock",
        "http://127.0.0.1:1",
        "3000",
    ]);
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert!(
        err(&o).contains("flag --control requires --extended"),
        "{}",
        err(&o)
    );
}

#[test]
fn control_socket_is_private_to_the_user() {
    let s = setup("control-mode");
    let mode = std::fs::metadata(&s.socket).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "{mode:o}");
}

#[test]
fn mapping_adds_reaches_lists_and_removes_a_reverse_mapping() {
    let s = setup("control-reverse");
    let target = echo();
    let (o, bind) = common::with_bindable_port(common::free_port, |bind| {
        mapping(
            &s.socket,
            &[
                "add",
                "web",
                &format!("R:127.0.0.1:{bind}:127.0.0.1:{target}"),
            ],
        )
    });
    let remote = format!("R:127.0.0.1:{bind}:127.0.0.1:{target}");
    assert!(o.status.success(), "{o:?}\n{}", s.client.logs());
    assert!(out(&o).contains("web"), "{}", out(&o));
    round_trip(bind);

    let o = mapping(&s.socket, &["list"]);
    assert!(o.status.success(), "{o:?}");
    let list = out(&o);
    assert!(list.contains("web") && list.contains(&remote), "{list}");
    assert!(list.contains("active"), "{list}");

    let o = mapping(&s.socket, &["remove", "web"]);
    assert!(o.status.success(), "{o:?}");
    assert!(free(bind), "the reverse bind is still open");
    let o = mapping(&s.socket, &["list"]);
    assert!(!out(&o).contains("web"), "{}", out(&o));
}

#[test]
fn mapping_adds_a_forward_mapping() {
    let s = setup("control-forward");
    let target = echo();
    let (o, local) = common::with_bindable_port(common::free_port, |local| {
        mapping(
            &s.socket,
            &[
                "add",
                "db",
                &format!("127.0.0.1:{local}:127.0.0.1:{target}"),
            ],
        )
    });
    assert!(o.status.success(), "{o:?}\n{}", s.client.logs());
    round_trip(local);
}

#[test]
fn mapping_reports_a_refusal_and_exits_1() {
    let s = setup("control-denied");
    let o = mapping(&s.socket, &["add", "low", "R:127.0.0.1:80:127.0.0.1:3000"]);
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert!(err(&o).contains("denied"), "{}", err(&o));
    let o = mapping(&s.socket, &["remove", "nope"]);
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert!(err(&o).contains("not found"), "{}", err(&o));
}

#[test]
fn mapping_replace_swaps_the_remote() {
    let s = setup("control-replace");
    let target = echo();
    let (o, a) = common::with_bindable_port(common::free_port, |a| {
        mapping(
            &s.socket,
            &["add", "web", &format!("R:127.0.0.1:{a}:127.0.0.1:{target}")],
        )
    });
    assert!(o.status.success(), "{o:?}");
    let (o, b) = add_on_free_port(&s.socket, &["--replace", "web"], |b| {
        format!("R:127.0.0.1:{b}:127.0.0.1:{target}")
    });
    assert!(o.status.success(), "{o:?}");
    round_trip(b);
    assert!(free(a), "the replaced bind is still open");
}

/// The wire shapes the GUI and other tools use (0010's control-API names).
#[test]
fn control_socket_speaks_json_lines() {
    let s = setup("control-json");
    let target = echo();
    // A port taken since it was picked is a bind-failed reply: ask again on another (crs-9ijd).
    let (mut reply, mut remote) = (serde_json::Value::Null, String::new());
    for _ in 0..10 {
        remote = format!("R:127.0.0.1:{}:127.0.0.1:{target}", common::free_port());
        let add = serde_json::json!({"cmd": "mapping.add", "id": "web", "remote": remote});
        reply = ask(&s.socket, &add.to_string());
        if !common::port_not_bindable(&reply.to_string()) {
            break;
        }
    }
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["mapping"]["id"], "web", "{reply}");
    assert_eq!(reply["mapping"]["state"], "active", "{reply}");

    let reply = ask(&s.socket, r#"{"cmd":"mapping.list"}"#);
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["mappings"][0]["remote"], remote.as_str(), "{reply}");

    let reply = ask(
        &s.socket,
        r#"{"cmd":"mapping.add","id":"web","remote":"R:127.0.0.1:80:x:1"}"#,
    );
    assert_eq!(reply["ok"], false, "{reply}");
    assert_eq!(reply["error"]["code"], "duplicate", "{reply}");

    let reply = ask(&s.socket, r#"{"cmd":"mapping.remove","id":"web"}"#);
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["closed"], 0, "{reply}");

    let reply = ask(&s.socket, r#"{"cmd":"nonsense"}"#);
    assert_eq!(reply["ok"], false, "{reply}");
    assert_eq!(reply["error"]["code"], "bad-request", "{reply}");
    let reply = ask(&s.socket, "not json");
    assert_eq!(reply["error"]["code"], "bad-request", "{reply}");
}

#[test]
fn control_socket_is_removed_when_the_client_exits() {
    let mut s = setup("control-exit");
    s.client.signal("TERM");
    s.client.wait_exit(Duration::from_secs(10));
    let deadline = Instant::now() + Duration::from_secs(5);
    while s.socket.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!s.socket.exists(), "the control socket was left behind");
}

#[test]
fn mapping_without_a_client_names_the_socket() {
    let dir = TempDir::new("control-none");
    let socket = dir.join("none.sock");
    let o = mapping(&socket, &["list"]);
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert!(err(&o).contains("none.sock"), "{}", err(&o));
}
