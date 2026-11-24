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
