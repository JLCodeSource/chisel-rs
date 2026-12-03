//! Process-level signal behaviour (B-130..B-135): what Go's `cos` package does on SIGINT/SIGTERM,
//! SIGHUP (`cos.AfterSignal`, share/cos/signal.go:34-47) and SIGUSR2 (`cos.GoStats`,
//! share/cos/signal.go:16-31), and the debug `tun: Unbound proxies` line (share/tunnel/tunnel.go:185).
#![cfg(unix)]

mod common;

use common::{Proc, StartError, with_free_ports};
use std::net::TcpListener;
use std::time::Duration;

const CHISEL: &str = env!("CARGO_BIN_EXE_chisel");

const SECS: fn(u64) -> Duration = Duration::from_secs;

/// A client whose server is unreachable, so it sits in the retry loop. `extra` goes before the
/// server argument.
fn retrying_client(extra: &[&str], min_retry: &str) -> Proc {
    with_free_ports(|[port]| retrying_client_on(port, extra, min_retry)).0
}

/// The same, with its local listener on `port`. Ready once it is in the retry loop, which it
/// reaches only after binding `port`; losing the port is fatal for it ("Client cannot listen
/// on", client/client.go:170-173).
fn retrying_client_on(port: u16, extra: &[&str], min_retry: &str) -> Result<Proc, StartError> {
    let remote = format!("{port}:127.0.0.1:9");
    let mut args = vec!["client"];
    args.extend_from_slice(extra);
    args.extend([
        "--min-retry-interval",
        min_retry,
        "--max-retry-interval",
        min_retry,
    ]);
    args.extend(["127.0.0.1:1", &remote]);
    Proc::start_ready(
        CHISEL,
        &args,
        &[],
        |client| client.logs().contains("Retrying in"),
        |log| log.contains("Client cannot listen on"),
    )
}

/// The hazard (crs-y6w): the client must bind the port the helper picked, and another process
/// can take it first. The client then exits ("Client cannot listen on"), and every test waited
/// 10 s for a "Retrying in" that never came. The helper must see the lost port, not wait on it.
#[test]
fn a_taken_client_port_is_reported_not_waited_on() {
    let decoy = TcpListener::bind("0.0.0.0:0").unwrap();
    let port = decoy.local_addr().unwrap().port();
    match retrying_client_on(port, &[], "30s") {
        Err(StartError::AddrInUse(_)) => {}
        Err(other) => panic!("expected an address-in-use failure, got {other:?}"),
        Ok(client) => panic!(
            "reported a retrying client on port {port}, which another listener owns:\n{}",
            client.logs()
        ),
    }
}

fn assert_stats_line(logs: &str) {
    let line = logs
        .lines()
        .find(|l| l.contains("received SIGUSR2"))
        .unwrap_or_else(|| panic!("no SIGUSR2 line:\n{logs}"));
    let rest = line
        .split("received SIGUSR2, go-routines: ")
        .nth(1)
        .expect(line);
    let (count, usage) = rest.split_once(", go-memory-usage: ").expect(line);
    assert!(count.parse::<u32>().unwrap() > 0, "{line}");
    assert!(usage.ends_with('B'), "{line}");
}

/// A server logs the stats line for `signal` and still shuts down cleanly afterwards.
fn assert_server_stats_on(signal: &str) {
    let mut server = Proc::start(
        CHISEL,
        &["server", "--host", "127.0.0.1", "--port", "0"],
        &[],
    );
    server.wait_log_count("Listening on", 1, SECS(10));
    server.signal(signal);
    server.wait_log_count("received SIGUSR2", 1, SECS(5));
    assert_stats_line(&server.logs());
    server.signal("TERM");
    assert_eq!(server.wait_exit(SECS(10)), Some(0), "{}", server.logs());
}

#[test]
fn server_sigusr2_logs_stats_and_keeps_running() {
    assert_server_stats_on("USR2");
}

#[test]
fn client_sigusr2_logs_stats_and_keeps_running() {
    let mut client = retrying_client(&[], "30s");
    client.wait_log_count("Retrying in", 1, SECS(10));
    client.signal("USR2");
    client.wait_log_count("received SIGUSR2", 1, SECS(5));
    assert_stats_line(&client.logs());
    client.signal("TERM");
    assert_eq!(client.wait_exit(SECS(10)), Some(0), "{}", client.logs());
}

#[test]
fn client_shutdown_during_retry_wait_logs_cancelled_and_exits_zero() {
    let mut client = retrying_client(&[], "30s");
    client.wait_log_count("Retrying in 30s", 1, SECS(10));
    client.signal("INT");
    assert_eq!(client.wait_exit(SECS(5)), Some(0), "{}", client.logs());
    assert!(
        client.logs().contains("client: Cancelled"),
        "{}",
        client.logs()
    );
}

#[test]
fn client_verbose_shutdown_logs_unbound_proxies_before_cancelled() {
    let mut client = retrying_client(&["-v"], "30s");
    client.wait_log_count("Retrying in", 1, SECS(10));
    client.signal("TERM");
    assert_eq!(client.wait_exit(SECS(5)), Some(0), "{}", client.logs());
    let logs = client.logs();
    let unbound = logs
        .find("client: tun: Unbound proxies")
        .unwrap_or_else(|| panic!("{logs}"));
    let cancelled = logs
        .find("client: Cancelled")
        .unwrap_or_else(|| panic!("{logs}"));
    assert!(unbound < cancelled, "{logs}");
}

#[test]
fn client_without_verbose_does_not_log_unbound_proxies() {
    let mut client = retrying_client(&[], "30s");
    client.wait_log_count("Retrying in", 1, SECS(10));
    client.signal("TERM");
    assert_eq!(client.wait_exit(SECS(5)), Some(0), "{}", client.logs());
    assert!(
        !client.logs().contains("Unbound proxies"),
        "{}",
        client.logs()
    );
}

#[test]
fn client_sighup_cuts_the_retry_wait_short() {
    let client = retrying_client(&[], "30s");
    client.wait_log_count("Retrying in 30s", 1, SECS(10));
    client.signal("HUP");
    // A retry now, not 30s from now: the next attempt fails and waits again.
    client.wait_log_count("Retrying in", 2, SECS(5));
    assert!(
        client.logs().contains("(Attempt: 1/unlimited)"),
        "{}",
        client.logs()
    );
}

/// Go registers the literal signal number 0x1f for its "SIGUSR2" stats line
/// (share/cos/signal.go:22), which is SIGSYS on Linux, so that is what a Go-compatible process
/// must answer to as well (the conformance suite sends it).
#[cfg(target_os = "linux")]
#[test]
fn server_stats_line_also_answers_gos_raw_signal_31() {
    assert_server_stats_on("31");
}
