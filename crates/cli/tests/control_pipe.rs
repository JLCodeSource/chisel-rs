//! Decision 0011 §8 on Windows: `chisel client --control <name>` serves the mapping operations
//! as newline-delimited JSON on the named pipe `\\.\pipe\<name>`, and `chisel mapping
//! --control <name>` drives it. The Unix-socket twin is `control.rs`.
#![cfg(windows)]

mod common;

use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Output};

use chisel_test_keys::{self as test_keys, TempFile};
use common::Proc;

const BIN: &str = env!("CARGO_BIN_EXE_chisel");
const DOMAIN: &str = "jlcodesource.github.io";

/// An extended server and a client with a key and a control pipe, connected.
struct Setup {
    _server: Proc,
    client: Proc,
    pipe: String,
    _files: [TempFile; 2],
}

fn setup(tag: &str) -> Setup {
    let key = test_keys::ed25519();
    let ids = serde_json::json!({ "alice": {
        "keys": [key.public_key().to_openssh().unwrap()],
        "mappings": { "max": 8, "forward": [{"to": "127.0.0.0/8", "ports": "1024-65535"}] }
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
    let pipe = format!("chisel-test-{tag}-{}", std::process::id());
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
            &pipe,
            &url,
        ],
        &[],
    );
    client.wait_log("Connected");
    Setup {
        _server: server,
        client,
        pipe,
        _files: [ids, key],
    }
}

fn mapping(pipe: &str, args: &[&str]) -> Output {
    let mut all = vec!["mapping", "--control", pipe];
    all.extend_from_slice(args);
    Command::new(BIN).args(&all).output().expect("run chisel")
}

/// One JSON line on the pipe, and the reply line, parsed.
fn ask(pipe: &str, line: &str) -> serde_json::Value {
    let path = format!(r"\\.\pipe\{pipe}");
    let mut conn = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    conn.write_all(format!("{line}\n").as_bytes()).unwrap();
    let mut reply = String::new();
    BufReader::new(conn).read_line(&mut reply).unwrap();
    serde_json::from_str(&reply).unwrap_or_else(|e| panic!("{e}: {reply:?}"))
}

#[test]
fn control_pipe_speaks_json_lines() {
    let s = setup("json");
    let reply = ask(&s.pipe, r#"{"cmd":"mapping.list"}"#);
    assert_eq!(reply["ok"], true, "{reply}\n{}", s.client.logs());
    assert_eq!(reply["mappings"], serde_json::json!([]), "{reply}");
    let reply = ask(&s.pipe, r#"{"cmd":"nonsense"}"#);
    assert_eq!(reply["ok"], false, "{reply}");
    assert_eq!(reply["error"]["code"], "bad-request", "{reply}");
}

#[test]
fn mapping_lists_and_reports_a_refusal_through_the_pipe() {
    let s = setup("cli");
    let o = mapping(&s.pipe, &["list"]);
    assert!(o.status.success(), "{o:?}\n{}", s.client.logs());
    let o = mapping(&s.pipe, &["remove", "nope"]);
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("not found"),
        "{o:?}"
    );
}

#[test]
fn a_second_client_cannot_take_a_live_pipe() {
    let s = setup("twice");
    let o = Command::new(BIN)
        .args([
            "client",
            "--extended",
            "--extension-domain",
            DOMAIN,
            "--control",
            &s.pipe,
        ])
        .args(["http://127.0.0.1:1", "3000"])
        .output()
        .expect("run chisel");
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("in use"),
        "{o:?}"
    );
}

#[test]
fn mapping_without_a_client_names_the_pipe() {
    let o = mapping("chisel-test-none", &["list"]);
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("chisel-test-none"),
        "{o:?}"
    );
}
