//! Shared process and port helpers for the CLI integration tests.
//!
//! The hazard these exist for: a port picked with [`free_port`] is free only until the next
//! `bind`, and any other listener on it makes a TCP connect probe succeed. So a server is never
//! declared ready by connecting to its port. [`Proc::start_server_on`] waits for the server's own
//! `Listening on` log line (printed only after a successful bind, by Go and Rust alike) and
//! treats a death by address-in-use as "pick another port".

#![allow(dead_code)] // each test binary uses a different subset

use std::ffi::OsStr;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const READY_WITHIN: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(10);

/// A port the kernel just handed out and released. Only as good as the next `bind`: whoever
/// uses it must cope with losing it (see [`start_server`]).
pub fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A running chisel whose stderr is collected on a background thread; killed on drop.
pub struct Proc {
    child: Child,
    log: Arc<Mutex<String>>,
    reader: Option<JoinHandle<()>>,
}

/// Why a server did not come up on the port it was given.
#[derive(Debug)]
pub enum StartError {
    /// Another socket owns the port: retry on a different one.
    AddrInUse(String),
    /// Any other early exit: a real failure, carrying the log.
    Failed(String),
}

impl Proc {
    pub fn start(bin: impl AsRef<OsStr>, args: &[&str], env: &[(&str, &str)]) -> Self {
        let mut child = Command::new(bin)
            .args(args)
            .envs(env.iter().copied())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run chisel");
        let log = Arc::new(Mutex::new(String::new()));
        let sink = Arc::clone(&log);
        let stderr = child.stderr.take().unwrap();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let mut log = sink.lock().unwrap();
                log.push_str(&line);
                log.push('\n');
            }
        });
        Proc {
            child,
            log,
            reader: Some(reader),
        }
    }

    pub fn logs(&self) -> String {
        self.log.lock().unwrap().clone()
    }

    /// Waits until the log contains `needle`; panics with the log after 10 s.
    pub fn wait_log(&self, needle: &str) {
        self.wait_log_count(needle, 1, READY_WITHIN);
    }

    /// Waits until the log has at least `n` occurrences of `needle`; panics with the log after
    /// `within`.
    pub fn wait_log_count(&self, needle: &str, n: usize, within: Duration) {
        let deadline = Instant::now() + within;
        while Instant::now() < deadline {
            if self.logs().matches(needle).count() >= n {
                return;
            }
            std::thread::sleep(POLL);
        }
        panic!("no {n}x {needle:?} within {within:?}:\n{}", self.logs());
    }

    /// Sends signal `name` (as `kill -s` spells it) to the process.
    #[cfg(unix)]
    pub fn signal(&self, name: &str) {
        let status = Command::new("kill")
            .args(["-s", name, &self.child.id().to_string()])
            .status()
            .expect("run kill");
        assert!(status.success());
    }

    /// Waits for the process to exit and returns its exit code, with its whole log collected;
    /// panics with the log after `within`.
    pub fn wait_exit(&mut self, within: Duration) -> Option<i32> {
        let deadline = Instant::now() + within;
        while Instant::now() < deadline {
            if let Some(status) = self.child.try_wait().unwrap() {
                self.drain_log();
                return status.code();
            }
            std::thread::sleep(POLL);
        }
        panic!("still running after {within:?}:\n{}", self.logs());
    }

    /// Lets the reader collect what an exited process wrote.
    fn drain_log(&mut self) {
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }

    /// Starts `bin args` and returns once `ready` holds for it. A process that exits first lost
    /// its port if `port_taken` says so of its log (retry on another port), and failed otherwise.
    /// Readiness must be something only this process can produce, never a connect probe.
    pub fn start_ready(
        bin: impl AsRef<OsStr>,
        args: &[&str],
        env: &[(&str, &str)],
        ready: impl Fn(&Proc) -> bool,
        port_taken: impl Fn(&str) -> bool,
    ) -> Result<Self, StartError> {
        let mut proc = Proc::start(bin, args, env);
        let deadline = Instant::now() + READY_WITHIN;
        loop {
            if proc.child.try_wait().unwrap().is_some() {
                proc.drain_log();
                let log = proc.logs();
                return Err(if port_taken(&log) {
                    StartError::AddrInUse(log)
                } else {
                    StartError::Failed(log)
                });
            }
            if ready(&proc) {
                return Ok(proc);
            }
            assert!(
                Instant::now() < deadline,
                "never became ready within {READY_WITHIN:?}:\n{}",
                proc.logs()
            );
            std::thread::sleep(POLL);
        }
    }

    /// Starts `bin server --host 127.0.0.1 --port <port> <extra>` and returns once it reports
    /// `Listening on`, which it logs only after binding, so the port is provably its own.
    pub fn start_server_on(
        bin: impl AsRef<OsStr>,
        port: u16,
        extra: &[&str],
        env: &[(&str, &str)],
    ) -> Result<Self, StartError> {
        let port_arg = port.to_string();
        let mut args = vec!["server", "--host", "127.0.0.1", "--port", &port_arg];
        args.extend_from_slice(extra);
        let mut proc = Proc::start(bin, &args, env);
        let deadline = Instant::now() + READY_WITHIN;
        loop {
            if proc.logs().contains("Listening on") {
                return Ok(proc);
            }
            if proc.child.try_wait().unwrap().is_some() {
                // Let the reader drain what the dead process wrote.
                if let Some(reader) = proc.reader.take() {
                    let _ = reader.join();
                }
                let log = proc.logs();
                return Err(if address_in_use(&log) {
                    StartError::AddrInUse(log)
                } else {
                    StartError::Failed(log)
                });
            }
            assert!(
                Instant::now() < deadline,
                "server never reported Listening on:\n{}",
                proc.logs()
            );
            std::thread::sleep(POLL);
        }
    }
}

/// Whether a log reports a failed bind because the address is taken (Go's and Rust's wording).
pub fn address_in_use(log: &str) -> bool {
    let log = log.to_lowercase();
    log.contains("address already in use") || log.contains("only one usage of each socket")
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Held while a process is being started on just-picked ports.
static STARTING: Mutex<()> = Mutex::new(());

/// Starts a server on a free port, picking another port if it loses the race for this one.
/// Starts are serialised so two servers cannot race for one just-released port.
pub fn start_server(bin: impl AsRef<OsStr>, extra: &[&str], env: &[(&str, &str)]) -> (Proc, u16) {
    let _one_at_a_time = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    for _ in 0..10 {
        let port = free_port();
        match Proc::start_server_on(bin.as_ref(), port, extra, env) {
            Ok(proc) => return (proc, port),
            Err(StartError::AddrInUse(_)) => continue,
            Err(StartError::Failed(log)) => panic!("server failed to start:\n{log}"),
        }
    }
    panic!("could not find a free port for a server");
}

/// Runs `start` on `N` fresh ports until it does not lose one of them to another process (at
/// most 10 tries); returns its result and the ports. Starts are serialised with
/// [`start_server`]'s so two of them cannot race for one just-released port.
pub fn with_free_ports<const N: usize, T>(
    mut start: impl FnMut([u16; N]) -> Result<T, StartError>,
) -> (T, [u16; N]) {
    let _one_at_a_time = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    for _ in 0..10 {
        let ports = std::array::from_fn(|_| free_port());
        match start(ports) {
            Ok(started) => return (started, ports),
            Err(StartError::AddrInUse(_)) => continue,
            Err(StartError::Failed(log)) => panic!("failed to start:\n{log}"),
        }
    }
    panic!("could not find {N} free port(s)");
}
