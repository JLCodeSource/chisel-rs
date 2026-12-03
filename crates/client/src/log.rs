//! The client's log lines go through its handle's [`Logger`](chisel_core::log::Logger):
//! `info!(log, …)` and `debug!(log, …)`, Go's `Infof`/`Debugf` on a `cio.Logger`.

pub(crate) use chisel_core::{log_debug as debug, log_info as info};

/// The client's default logger: Go's `client: ` lines on stderr, without debug lines.
pub(crate) fn stderr() -> &'static chisel_core::log::Logger {
    static STDERR: std::sync::LazyLock<chisel_core::log::Logger> =
        std::sync::LazyLock::new(|| chisel_core::log::Logger::new("client", false, None));
    &STDERR
}
