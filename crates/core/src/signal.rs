//! Graceful shutdown on SIGINT/SIGTERM, like Go's `cos.InterruptContext`.

use std::future::Future;

/// What `chisel server` and `chisel client` install at startup: the SIGUSR2 stats logger (Go's
/// `go cos.GoStats()`) and the interrupt future (Go's `cos.InterruptContext()`). Must be called
/// inside a tokio runtime.
pub fn install() -> impl Future<Output = ()> {
    spawn_stats();
    interrupt()
}

/// Registers the handlers now and returns a future that resolves at the first SIGINT or
/// SIGTERM. A second signal forces an immediate exit with status 1. Must be called inside a
/// tokio runtime.
fn interrupt() -> impl Future<Output = ()> {
    let mut signals = Signals::register();
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        signals.next().await;
        let _ = tx.send(());
        signals.next().await;
        crate::log::print_stamped("second interrupt signal, forcing exit");
        std::process::exit(1);
    });
    async move {
        let _ = rx.await;
    }
}

/// Go's `sizestr.ToString`: 3 significant figures, decimal (1000) scales.
pub fn size_string(bytes: u64) -> String {
    const SCALES: [&str; 7] = ["B", "KB", "MB", "GB", "TB", "PB", "XB"];
    let mut value = bytes as f64;
    let mut scale = 0;
    while scale < SCALES.len() - 1 && value >= 1000.0 {
        value /= 1000.0;
        scale += 1;
    }
    // `ToPrecision(value, 3)`: round to three significant figures.
    let digits_before_point = if value == 0.0 {
        1
    } else {
        value.log10().floor() as i32 + 1
    };
    let step = 10f64.powi(3 - digits_before_point);
    let rounded = (value * step).round() / step;
    if rounded >= 1000.0 && scale < SCALES.len() - 1 {
        return format!("1{}", SCALES[scale + 1]);
    }
    format!("{rounded}{}", SCALES[scale])
}

/// The SIGUSR2 line (Go's `cos.GoStats`, share/cos/signal.go:25-28). The wording is Go's so log
/// scrapers keep working, but the numbers are the Rust process's: live async tasks stand in for
/// goroutines, and the resident set size for the Go heap's `Alloc`.
pub fn stats_line(tasks: usize, rss_bytes: u64) -> String {
    format!(
        "received SIGUSR2, go-routines: {tasks}, go-memory-usage: {}",
        size_string(rss_bytes)
    )
}

/// The lines the SIGUSR2 stats add after Go's, one for each extension with counters
/// (decision 0016 open question 4); none without the `ext` feature.
pub fn extension_stats() -> Vec<String> {
    #[cfg(feature = "ext")]
    return crate::ext::counter_report();
    #[cfg(not(feature = "ext"))]
    Vec::new()
}

/// Resident set size in bytes (`VmRSS`); 0 where `/proc` is unavailable. Only the POSIX
/// SIGUSR2 stats logger reports it.
#[cfg(unix)]
fn resident_bytes() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            let kb = status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?;
            kb.trim().trim_end_matches("kB").trim().parse::<u64>().ok()
        })
        .map_or(0, |kb| kb * 1024)
}

/// Starts logging a stats line on every SIGUSR2 (POSIX only, like Go's `cos.GoStats`; a no-op
/// elsewhere). The handler is registered before this returns, so an early SIGUSR2 is never fatal.
/// Must be called inside a tokio runtime.
fn spawn_stats() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut usr2 = signal(SignalKind::user_defined2()).expect("cannot register SIGUSR2");
        // Go hard-codes 0x1f for "SIGUSR2" (share/cos/signal.go:22): SIGSYS on Linux. Answer to
        // it as well so Go-compatible tooling that sends that number gets the stats line.
        let mut go_raw = cfg!(target_os = "linux")
            .then(|| signal(SignalKind::from_raw(0x1f)).expect("cannot register signal 31"));
        tokio::spawn(async move {
            loop {
                let raw = async {
                    match go_raw.as_mut() {
                        Some(s) => s.recv().await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! { _ = usr2.recv() => {}, _ = raw => {} }
                let tasks = tokio::runtime::Handle::current()
                    .metrics()
                    .num_alive_tasks();
                crate::log::print_stamped(&stats_line(tasks, resident_bytes()));
                for line in extension_stats() {
                    crate::log::print_stamped(&line);
                }
            }
        });
    }
}

/// Resolves after `d`, or at the next SIGHUP (Go's `cos.AfterSignal`), whichever is first. Unlike
/// Go, which restores the default action when the wait ends, the SIGHUP handler stays installed
/// afterwards, so a SIGHUP outside a retry wait is ignored rather than fatal.
pub async fn sleep_or_hangup(d: std::time::Duration) {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut hup) = signal(SignalKind::hangup()) {
            tokio::select! {
                () = tokio::time::sleep(d) => {}
                _ = hup.recv() => {}
            }
            return;
        }
    }
    tokio::time::sleep(d).await;
}

#[cfg(unix)]
struct Signals(tokio::signal::unix::Signal, tokio::signal::unix::Signal);

#[cfg(unix)]
impl Signals {
    fn register() -> Self {
        use tokio::signal::unix::{SignalKind, signal};
        let on = |kind| signal(kind).expect("cannot register signal handler");
        Signals(on(SignalKind::interrupt()), on(SignalKind::terminate()))
    }

    async fn next(&mut self) {
        tokio::select! { _ = self.0.recv() => {}, _ = self.1.recv() => {} }
    }
}

#[cfg(not(unix))]
struct Signals;

#[cfg(not(unix))]
impl Signals {
    fn register() -> Self {
        Signals
    }

    async fn next(&mut self) {
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn size_string_matches_gos_sizestr() {
        let cases = [
            (0, "0B"),
            (999, "999B"),
            (1000, "1KB"),
            (1536, "1.54KB"),
            (123_456, "123KB"),
            (999_999, "1MB"),
            (5_242_880, "5.24MB"),
            (3_000_000_000, "3GB"),
        ];
        for (n, want) in cases {
            assert_eq!(size_string(n), want, "{n}");
        }
    }

    #[test]
    fn stats_line_has_gos_wording() {
        assert_eq!(
            stats_line(12, 5_242_880),
            "received SIGUSR2, go-routines: 12, go-memory-usage: 5.24MB"
        );
    }

    #[tokio::test]
    async fn sleep_or_hangup_waits_out_the_duration() {
        let t = std::time::Instant::now();
        sleep_or_hangup(Duration::from_millis(120)).await;
        assert!(t.elapsed() >= Duration::from_millis(100));
    }
}
