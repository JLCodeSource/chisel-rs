//! crs-wwxa.18: with `--extended`, a start-up warning for each way the defaults leave a peer
//! exposed (T-AUTH-2, T-AUTH-3, T-NET-1, T-PLAIN-5); without it none, as in Go (B-209).
#![cfg(unix)]

mod common;

use common::{Proc, with_free_ports};

const CHISEL: &str = env!("CARGO_BIN_EXE_chisel");

/// A server's log once it listens, started with `extra` and `env`.
fn server(extra: &[&str], env: &[(&str, &str)]) -> String {
    let (server, _) = with_free_ports(|[port]| Proc::start_server_on(CHISEL, port, extra, env));
    server.logs()
}

/// A client's log once it is in its retry loop, started with `extra` and `env`.
fn client(extra: &[&str], env: &[(&str, &str)]) -> String {
    let (client, _) = with_free_ports(|[port]| {
        let remote = format!("{port}:127.0.0.1:9");
        let mut args = vec!["client", "--min-retry-interval", "1s"];
        args.extend_from_slice(extra);
        args.extend(["127.0.0.1:1", &remote]);
        Proc::start_ready(
            CHISEL,
            &args,
            env,
            |c| c.logs().contains("Retrying in"),
            common::address_in_use,
        )
    });
    client.logs()
}

fn warnings(log: &str) -> Vec<&str> {
    log.lines().filter(|l| l.contains("Warning:")).collect()
}

/// Whether exactly one warning in `log` contains each of `needles`, and no other.
fn assert_warned(log: &str, needles: &[&str]) {
    let found = warnings(log);
    assert_eq!(found.len(), needles.len(), "{found:#?}\n{log}");
    for needle in needles {
        assert_eq!(
            found.iter().filter(|l| l.contains(needle)).count(),
            1,
            "{needle}: {found:#?}"
        );
    }
}

#[test]
fn an_open_extended_server_warns() {
    let log = server(&["--extended"], &[]);
    assert_warned(&log, &["no --auth, --authfile or --identities"]);
}

#[test]
fn a_server_with_any_login_is_not_open() {
    let ids = common::TempDir::new("warn-ids");
    let file = ids.join("ids.json");
    std::fs::write(&file, "{}").unwrap();
    let by_env = server(&["--extended"], &[("AUTH", "u:p")]);
    assert_warned(&by_env, &[]);
    let by_flag = server(&["--extended", "--auth", "u:p"], &[]);
    assert_warned(&by_flag, &["--auth on the command line"]);
    let by_ids = server(&["--extended", "--identities", file.to_str().unwrap()], &[]);
    assert_warned(&by_ids, &[]);
}

#[test]
fn half_a_tls_configuration_warns() {
    for half in ["--tls-key", "--tls-cert"] {
        let log = server(&["--extended", "--auth", "u:p", half, "/nonexistent"], &[]);
        assert_warned(
            &log,
            &[
                "only one of --tls-key and --tls-cert",
                "--auth on the command line",
            ],
        );
    }
}

#[test]
fn a_plain_server_warns_of_nothing() {
    for extra in [
        &[][..],
        &["--tls-key", "/nonexistent"][..],
        &["--auth", "u:p"][..],
    ] {
        assert_warned(&server(extra, &[]), &[]);
    }
}

#[test]
fn an_extended_client_warns_of_what_it_leaves_open() {
    let log = client(&["--extended"], &[]);
    assert_warned(&log, &["no --fingerprint"]);
    let log = client(&["--extended", "--auth", "u:p", "--tls-skip-verify"], &[]);
    assert_warned(
        &log,
        &[
            "no --fingerprint",
            "--auth on the command line",
            "--tls-skip-verify",
        ],
    );
    let pinned = "SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=";
    let log = client(&["--extended", "--fingerprint", pinned], &[("AUTH", "u:p")]);
    assert_warned(&log, &[]);
}

#[test]
fn a_plain_client_warns_of_nothing() {
    let log = client(&["--auth", "u:p", "--tls-skip-verify"], &[]);
    assert_warned(&log, &[]);
}
