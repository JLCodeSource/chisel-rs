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
        let deadline = Instant::now() + READY_WITHIN;
        while Instant::now() < deadline {
            if self.logs().contains(needle) {
                return;
            }
            std::thread::sleep(POLL);
        }
        panic!("no {needle:?} within {READY_WITHIN:?}:\n{}", self.logs());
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

fn address_in_use(log: &str) -> bool {
    let log = log.to_lowercase();
    log.contains("address already in use") || log.contains("only one usage of each socket")
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Starts a server on a free port, picking another port if it loses the race for this one.
/// Starts are serialised so two servers cannot race for one just-released port.
pub fn start_server(bin: impl AsRef<OsStr>, extra: &[&str], env: &[(&str, &str)]) -> (Proc, u16) {
    static STARTING: Mutex<()> = Mutex::new(());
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
