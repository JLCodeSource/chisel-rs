//! Process-level signal behaviour (B-130..B-135): what Go's `cos` package does on SIGINT/SIGTERM,
//! SIGHUP (`cos.AfterSignal`, share/cos/signal.go:34-47) and SIGUSR2 (`cos.GoStats`,
//! share/cos/signal.go:16-31), and the debug `tun: Unbound proxies` line (share/tunnel/tunnel.go:185).
#![cfg(unix)]

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A running chisel whose stderr is collected line by line on a background thread.
struct Proc {
    child: Child,
    log: Arc<Mutex<String>>,
}

impl Proc {
    fn start(args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_chisel"))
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

    /// Waits until the log has at least `n` occurrences of `needle`.
    fn wait_log(&self, needle: &str, n: usize, within: Duration) {
        let deadline = Instant::now() + within;
        while Instant::now() < deadline {
            if self.logs().matches(needle).count() >= n {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("no {n}x {needle:?} within {within:?}:\n{}", self.logs());
    }

    fn signal(&self, name: &str) {
        let status = Command::new("kill")
            .args(["-s", name, &self.child.id().to_string()])
            .status()
            .expect("run kill");
        assert!(status.success());
    }

    fn wait_exit(&mut self, within: Duration) -> Option<i32> {
        let deadline = Instant::now() + within;
        while Instant::now() < deadline {
            if let Some(status) = self.child.try_wait().unwrap() {
                std::thread::sleep(Duration::from_millis(100));
                return status.code();
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("still running after {within:?}:\n{}", self.logs());
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const SECS: fn(u64) -> Duration = Duration::from_secs;

/// A client whose server is unreachable, so it sits in the retry loop. `extra` goes before the
/// server argument.
fn retrying_client(extra: &[&str], min_retry: &str) -> Proc {
    let port = std::net::TcpListener::bind("0.0.0.0:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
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
    Proc::start(&args)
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

#[test]
fn server_sigusr2_logs_stats_and_keeps_running() {
    let mut server = Proc::start(&["server", "--host", "127.0.0.1", "--port", "0"]);
    server.wait_log("Listening on", 1, SECS(10));
    server.signal("USR2");
    server.wait_log("received SIGUSR2", 1, SECS(5));
    assert_stats_line(&server.logs());
    server.signal("TERM");
    assert_eq!(server.wait_exit(SECS(10)), Some(0), "{}", server.logs());
}

#[test]
fn client_sigusr2_logs_stats_and_keeps_running() {
    let mut client = retrying_client(&[], "30s");
    client.wait_log("Retrying in", 1, SECS(10));
    client.signal("USR2");
    client.wait_log("received SIGUSR2", 1, SECS(5));
    assert_stats_line(&client.logs());
    client.signal("TERM");
    assert_eq!(client.wait_exit(SECS(10)), Some(0), "{}", client.logs());
}

#[test]
fn client_shutdown_during_retry_wait_logs_cancelled_and_exits_zero() {
    let mut client = retrying_client(&[], "30s");
    client.wait_log("Retrying in 30s", 1, SECS(10));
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
    client.wait_log("Retrying in", 1, SECS(10));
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
    client.wait_log("Retrying in", 1, SECS(10));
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
    client.wait_log("Retrying in 30s", 1, SECS(10));
    client.signal("HUP");
    // A retry now, not 30s from now: the next attempt fails and waits again.
    client.wait_log("Retrying in", 2, SECS(5));
    assert!(
        client.logs().contains("(Attempt: 1/unlimited)"),
        "{}",
        client.logs()
    );
}

/// Go registers the literal signal number 0x1f for its "SIGUSR2" stats line
/// (share/cos/signal.go:22), which is SIGSYS on Linux, so that is what a Go-compatible process
/// must answer to as well (the conformance suite sends it).
#[test]
fn server_stats_line_also_answers_gos_raw_signal_31() {
    let mut server = Proc::start(&["server", "--host", "127.0.0.1", "--port", "0"]);
    server.wait_log("Listening on", 1, SECS(10));
    server.signal("31");
    server.wait_log("received SIGUSR2", 1, SECS(5));
    assert_stats_line(&server.logs());
    server.signal("TERM");
    assert_eq!(server.wait_exit(SECS(10)), Some(0), "{}", server.logs());
}
