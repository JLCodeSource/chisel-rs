//! Log hygiene (crs-wwxa.12): no secret reaches a log line. Real binaries run at verbose
//! logging with a known marker in every place a secret can come from, and drive a login, a
//! failed login, a key login, a proxy connection and a chain; no marker may appear in any
//! process's output.
#![cfg(unix)]

mod common;

use chisel_test_keys::{TempFile, ed25519, openssh};
use common::{Proc, StartError, free_port, port_not_bindable};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CHISEL: &str = env!("CARGO_BIN_EXE_chisel");

// Each marker names where it was planted.
const SERVER_FLAG_PW: &str = "MARK-server-auth-flag";
const SERVER_KEY_SEED: &str = "MARK-server-key-seed";
const AUTHFILE_OTHER_PW: &str = "MARK-authfile-other-pw";
const HOP_PW: &str = "MARK-hop-authfile-pw";
const CLIENT_PW: &str = "MARK-admin-pw";
const WRONG_PW: &str = "MARK-wrong-password";
const ENV_PW: &str = "MARK-env-auth-pw";
const PROXY_PW: &str = "MARK-proxy-url-pw";
const BAD_PROXY_PW: &str = "MARK-bad-proxy-url-pw";
const HEADER: &str = "MARK-authorization-header";
const KEY_COMMENT: &str = "MARK-key-comment";

/// A CONNECT proxy that checks its credentials arrive, and what it was asked for.
struct Proxy {
    port: u16,
    saw_credentials: Arc<Mutex<bool>>,
}

fn proxy() -> Proxy {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let saw = Arc::new(Mutex::new(false));
    let seen = saw.clone();
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let seen = seen.clone();
            std::thread::spawn(move || relay(client, seen));
        }
    });
    Proxy {
        port,
        saw_credentials: saw,
    }
}

fn relay(mut client: TcpStream, saw: Arc<Mutex<bool>>) {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if client.read(&mut byte).unwrap_or(0) == 0 {
            return;
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    *saw.lock().unwrap() |= head.contains("Proxy-Authorization: Basic ");
    let target = head.split_whitespace().nth(1).unwrap_or_default();
    let Ok(upstream) = TcpStream::connect(target) else {
        return;
    };
    client
        .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
        .unwrap();
    let (mut a, b) = (client.try_clone().unwrap(), upstream.try_clone().unwrap());
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut a, &mut b.try_clone().unwrap());
    });
    let mut up = upstream;
    let _ = std::io::copy(&mut up, &mut client);
}

/// `who` reached "Connected": a login that did not happen would prove nothing.
fn assert_connected(who: &str, client: &Proc) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        if client.logs().contains("Connected") {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("{who} never connected:\n{}", client.logs());
}

fn server(port: u16, extra: &[&str]) -> Result<Proc, StartError> {
    let mut args = vec!["-v"];
    args.extend_from_slice(extra);
    Proc::start_server_on(CHISEL, port, &args, &[])
}

/// Starts a client with `args` and a remote that listens on a port from `pick`; if the client
/// says it cannot listen on that port (another process took it between the pick and the bind),
/// starts it again on the next pick, at most 10 times (crs-yiyw).
fn client_on(mut pick: impl FnMut() -> u16, args: &[&str], env: &[(&str, &str)]) -> Proc {
    for _ in 0..10 {
        let remote = format!("{}:127.0.0.1:9", pick());
        let mut all = vec!["client", "-v"];
        all.extend_from_slice(args);
        all.push(&remote);
        // "Connecting to" comes after the client has checked it can listen on its remotes.
        let started = Proc::start_ready(
            CHISEL,
            &all,
            env,
            |c| c.logs().contains("Connecting to"),
            port_not_bindable,
        );
        match started {
            Err(StartError::AddrInUse(_)) => continue,
            other => return other.unwrap_or_else(|e| panic!("{e:?}")),
        }
    }
    panic!("no free port for a client");
}

#[test]
fn a_client_whose_port_is_taken_starts_again_on_another() {
    let (main, [main_port]) = common::with_free_ports(|[port]| server(port, &[]));
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let taken_port = taken.local_addr().unwrap().port();
    let mut ports = vec![taken_port, free_port()].into_iter();
    let url = format!("http://127.0.0.1:{main_port}");
    let started = client_on(|| ports.next().unwrap(), &[&url], &[]);
    assert_connected("the retried client", &started);
    drop(main);
}

#[test]
fn no_secret_reaches_a_log() {
    let key = ed25519();
    let mut commented = key.clone();
    commented.set_comment(KEY_COMMENT);
    let private = openssh(&commented);
    // A line of the private key's body: it must never be printed.
    let body_line = private.lines().nth(1).expect("a key body").to_owned();
    let key_file = TempFile::new("id_ed25519", &private);
    let public = commented.public_key().to_openssh().unwrap();
    let identities = TempFile::new(
        "identities.json",
        &serde_json::json!({"alice": {"keys": [public], "remotes": ["*"]}}).to_string(),
    );
    let authfile = TempFile::new(
        "users.json",
        &serde_json::json!({
            format!("admin:{CLIENT_PW}"): [""],
            format!("other:{AUTHFILE_OTHER_PW}"): [""],
        })
        .to_string(),
    );
    let hop_authfile = TempFile::new(
        "hop.json",
        &serde_json::json!({format!("hop:{HOP_PW}"): [""]}).to_string(),
    );

    let ((main, hop), [main_port, hop_port]) = common::with_free_ports(|[main_port, hop_port]| {
        let main = server(
            main_port,
            &[
                "--extended",
                "--authfile",
                authfile.path(),
                "--auth",
                &format!("srv:{SERVER_FLAG_PW}"),
                "--identities",
                identities.path(),
                "--key",
                SERVER_KEY_SEED,
            ],
        )?;
        let hop = server(hop_port, &["--authfile", hop_authfile.path()])?;
        Ok((main, hop))
    });
    let main_url = format!("http://127.0.0.1:{main_port}");
    let hop_url = format!("http://127.0.0.1:{hop_port}");
    let proxy = proxy();

    // A password login through a proxy that wants credentials, with an Authorization header.
    let proxied = client_on(
        free_port,
        &[
            "--auth",
            &format!("admin:{CLIENT_PW}"),
            "--header",
            &format!("Authorization: Bearer {HEADER}"),
            "--proxy",
            &format!("http://puser:{PROXY_PW}@127.0.0.1:{}", proxy.port),
            &main_url,
        ],
        &[],
    );
    assert_connected("proxied login", &proxied);
    assert!(
        *proxy.saw_credentials.lock().unwrap(),
        "the proxy was not asked with credentials: the test proves nothing"
    );

    // A failed login, from the flag and from the environment.
    let wrong = client_on(
        free_port,
        &["--auth", &format!("admin:{WRONG_PW}"), &main_url],
        &[],
    );
    main.wait_log("Login failed for user");
    let wrong_env = client_on(
        free_port,
        &[&main_url],
        &[("CHISEL_AUTH", &format!("other:{ENV_PW}"))],
    );
    main.wait_log_count("Login failed for user", 2, Duration::from_secs(10));

    // A key login.
    let keyed = client_on(
        free_port,
        &["--extended", "--identity", key_file.path(), &main_url],
        &[],
    );
    assert_connected("key login", &keyed);

    // A proxy URL that does not parse.
    // It stops on its proxy URL before it binds anything, so no port can be lost to it.
    let bad_proxy = format!("http://puser:{BAD_PROXY_PW}%zz@127.0.0.1:1");
    let bad = Proc::start(
        CHISEL,
        &[
            "client",
            "-v",
            "--proxy",
            &bad_proxy,
            &main_url,
            "9:127.0.0.1:9",
        ],
        &[],
    );

    // A chain, with the hop's password in the chain file.
    let chain_file = TempFile::new(
        "chain.json",
        &serde_json::json!({"hops": [{"server": hop_url, "auth": format!("hop:{HOP_PW}")}]})
            .to_string(),
    );
    let chained = client_on(
        free_port,
        &[
            "--extended",
            "--chain",
            &format!("@{}", chain_file.path()),
            "--auth",
            &format!("admin:{CLIENT_PW}"),
            &main_url,
        ],
        &[],
    );
    assert_connected("chain", &chained);

    let mut bad = bad;
    bad.wait_exit(Duration::from_secs(10));

    let secrets = [
        SERVER_FLAG_PW,
        SERVER_KEY_SEED,
        CLIENT_PW,
        AUTHFILE_OTHER_PW,
        HOP_PW,
        CLIENT_PW,
        WRONG_PW,
        ENV_PW,
        PROXY_PW,
        BAD_PROXY_PW,
        HEADER,
        KEY_COMMENT,
        &body_line,
    ];
    let logs = [
        ("main server", main.logs()),
        ("hop server", hop.logs()),
        ("proxied client", proxied.logs()),
        ("wrong-password client", wrong.logs()),
        ("env-auth client", wrong_env.logs()),
        ("key client", keyed.logs()),
        ("bad-proxy client", bad.logs()),
        ("chain client", chained.logs()),
    ];
    let leaks: Vec<String> = logs
        .iter()
        .flat_map(|(who, log)| {
            secrets
                .iter()
                .filter(|secret| log.contains(**secret))
                .map(move |secret| format!("{who} logged {secret:?}"))
        })
        .collect();
    assert!(
        leaks.is_empty(),
        "{}\n{}",
        leaks.join("\n"),
        logs.iter()
            .map(|(who, log)| format!("--- {who}\n{log}"))
            .collect::<String>()
    );
}
