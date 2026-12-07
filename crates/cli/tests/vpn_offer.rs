//! The client side of the reverse VPN (decision 0013 §3, §7), with real binaries: `--vpn-offer`
//! reports what the server decided, and a client that asked for nothing else stops when every
//! offer is refused.

mod common;

use chisel_test_keys::{TempFile, ed25519, openssh};
use common::{Proc, with_free_ports};
use std::time::Duration;

const CHISEL: &str = env!("CARGO_BIN_EXE_chisel");
const DOMAIN: &str = "test.example";
const WITHIN: Duration = Duration::from_secs(15);

/// A key, and a server whose identity `alice` has it and the VPN policy `vpn`.
struct Setup {
    key_file: TempFile,
    _identities: TempFile,
    server: Proc,
    url: String,
}

fn setup(vpn: serde_json::Value, server_flags: &[&str]) -> Setup {
    let key = ed25519();
    let key_file = TempFile::new("id_ed25519", &openssh(&key));
    let public = key.public_key().to_openssh().unwrap();
    let identities = TempFile::new(
        "identities.json",
        &serde_json::json!({"alice": {"keys": [public], "remotes": ["*"], "vpn": vpn}}).to_string(),
    );
    let mut flags = vec!["--extended", "--extension-domain", DOMAIN, "--identities"];
    flags.push(identities.path());
    flags.extend_from_slice(server_flags);
    let (server, [port]) =
        with_free_ports(|[port]| Proc::start_server_on(CHISEL, port, &flags, &[]));
    Setup {
        key_file,
        _identities: identities,
        server,
        url: format!("http://127.0.0.1:{port}"),
    }
}

/// A client of `s` that offers `offers` and asks for nothing else.
fn offering(s: &Setup, offers: &[&str]) -> Proc {
    let mut args = vec![
        "client",
        "--extended",
        "--extension-domain",
        DOMAIN,
        "--identity",
        s.key_file.path(),
    ];
    for offer in offers {
        args.extend(["--vpn-offer", offer]);
    }
    args.push(&s.url);
    Proc::start(CHISEL, &args, &[])
}

/// With every offer refused and nothing else asked for, the client says why and exits non-zero.
#[test]
fn a_client_whose_offers_are_all_refused_exits_non_zero() {
    let s = setup(
        serde_json::json!({"allow": ["10.0.0.0/8"], "offer": [{"to": "10.9.0.0/16"}]}),
        &["--vpn", "--vpn-offer"],
    );
    let mut client = offering(&s, &["192.168.1.0/24"]);
    let code = client.wait_exit(WITHIN);
    let log = client.logs();
    assert_ne!(code, Some(0), "{log}");
    assert!(
        log.contains("server refused offer 192.168.1.0/24: not-authorised"),
        "{log}"
    );
}

/// An identity with no right to offer gets the whole request refused, which ends the client
/// the same way.
#[test]
fn a_client_whose_request_is_refused_exits_non_zero() {
    let s = setup(
        serde_json::json!({"allow": ["10.0.0.0/8"]}),
        &["--vpn", "--vpn-offer"],
    );
    let mut client = offering(&s, &["192.168.1.0/24"]);
    let code = client.wait_exit(WITHIN);
    let log = client.logs();
    assert_ne!(code, Some(0), "{log}");
    assert!(
        log.contains("vpn-offer not allowed for this identity"),
        "{log}"
    );
}

/// With some offers accepted the client keeps running, reporting each refusal.
#[test]
fn a_client_with_an_accepted_offer_keeps_running() {
    let s = setup(
        serde_json::json!({"allow": ["10.0.0.0/8"], "offer": [{"to": "10.9.0.0/16"}]}),
        &["--vpn", "--vpn-offer"],
    );
    let mut client = offering(&s, &["10.9.0.0/16", "172.16.0.0/12"]);
    client.wait_log("server refused offer 172.16.0.0/12: not-authorised");
    client.wait_log("offer 10.9.0.0/16 accepted");
    std::thread::sleep(Duration::from_millis(500));
    assert!(client.is_running(), "{}", client.logs());
}

/// A server that does not take offers is the named error, and a client that asked for nothing
/// else exits non-zero.
#[test]
fn a_server_without_vpn_offer_ends_an_offer_only_client() {
    let s = setup(serde_json::json!({"allow": ["10.0.0.0/8"]}), &["--vpn"]);
    let mut client = offering(&s, &["10.9.0.0/16"]);
    let code = client.wait_exit(WITHIN);
    let log = client.logs();
    assert_ne!(code, Some(0), "{log}");
    assert!(
        log.contains("server did not negotiate the vpn-offer extension"),
        "{log}"
    );
    drop(s.server);
}
