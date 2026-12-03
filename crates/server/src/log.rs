//! The server's log lines go through its handle's [`Logger`](chisel_core::log::Logger):
//! `info!(log, …)` and `debug!(log, …)`, Go's `Infof`/`Debugf` on a `cio.Logger`.

pub(crate) use chisel_core::{log_debug as debug, log_info as info};

/// The server's default logger: Go's `server: ` lines on stderr, without debug lines.
pub(crate) fn stderr() -> chisel_core::log::Logger {
    chisel_core::log::Logger::new("server", false, None)
}
