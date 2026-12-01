//! Graceful shutdown on SIGINT/SIGTERM, like Go's `cos.InterruptContext`.

use std::future::Future;

/// Registers the handlers now and returns a future that resolves at the first SIGINT or
/// SIGTERM. A second signal forces an immediate exit with status 1. Must be called inside a
/// tokio runtime.
pub fn interrupt() -> impl Future<Output = ()> {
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
pub fn size_string(_bytes: u64) -> String {
    todo!()
}

/// The SIGUSR2 line (Go's `cos.GoStats`): live async tasks stand in for goroutines and the
/// resident set size for the Go heap's `Alloc`.
pub fn stats_line(_tasks: usize, _rss_bytes: u64) -> String {
    todo!()
}

/// Resolves after `d`, or at the next SIGHUP (Go's `cos.AfterSignal`), whichever is first.
pub async fn sleep_or_hangup(_d: std::time::Duration) {
    todo!()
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
