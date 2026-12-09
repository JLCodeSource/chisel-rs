//! crs-ovga, decision 0007 §10 answer 4: a `chisel client` whose only job is the VPN
//! (`--vpn-socks`, `--vpn-http`) exits non-zero when the VPN cannot be set up, with the reason,
//! and keeps running when it has something else to do.

mod common;

use chisel_test_keys::{TempFile, ed25519, openssh};
use common::{Proc, with_free_ports};
use std::time::Duration;

const CHISEL: &str = env!("CARGO_BIN_EXE_chisel");
const DOMAIN: &str = "test.example";
const WITHIN: Duration = Duration::from_secs(15);

/// A server with extensions but no `--vpn`, so no client's VPN can be set up, and a key file
/// that server knows as `alice`.
struct Setup {
    key_file: TempFile,
    _identities: TempFile,
    _server: Proc,
    url: String,
}

fn setup() -> Setup {
    let key = ed25519();
    let key_file = TempFile::new("id_ed25519", &openssh(&key));
    let public = key.public_key().to_openssh().unwrap();
    let identities = TempFile::new(
        "identities.json",
        &serde_json::json!({"alice": {"keys": [public], "remotes": ["*"]}}).to_string(),
    );
    let flags = [
        "--extended",
        "--extension-domain",
        DOMAIN,
        "--identities",
        identities.path(),
    ];
    let (server, [port]) =
        with_free_ports(|[port]| Proc::start_server_on(CHISEL, port, &flags, &[]));
    Setup {
        key_file,
        _identities: identities,
        _server: server,
        url: format!("http://127.0.0.1:{port}"),
    }
}

/// A client of `s` with `extra` flags and the server's URL (then `remotes`).
fn client(s: &Setup, extra: &[&str], remotes: &[&str]) -> Proc {
    let mut args = vec![
        "client",
        "--extended",
        "--extension-domain",
        DOMAIN,
        "--identity",
        s.key_file.path(),
    ];
    args.extend_from_slice(extra);
    args.push(&s.url);
    args.extend_from_slice(remotes);
    Proc::start(CHISEL, &args, &[])
}

/// Nothing but a proxy asked for, and the server offers no VPN: the client says why and exits.
#[test]
fn a_vpn_only_client_exits_non_zero_when_the_vpn_cannot_be_set_up() {
    let s = setup();
    for proxy in ["--vpn-socks", "--vpn-http"] {
        let mut c = client(&s, &[proxy, "127.0.0.1:0"], &[]);
        let code = c.wait_exit(WITHIN);
        let log = c.logs();
        assert_ne!(code, Some(0), "{proxy}: {log}");
        assert!(
            log.contains("server did not negotiate the vpn extension"),
            "{proxy}: {log}"
        );
    }
}
