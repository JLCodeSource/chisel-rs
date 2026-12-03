//! The server's log lines: `server: <message>` on stderr, like Go's `cio.Logger`.

/// One info-level line. Sub-loggers put their scope in the message (`users: ...`).
macro_rules! info {
    ($log:expr, $($arg:tt)*) => { chisel_core::log_info!($log, $($arg)*) };
}

/// One debug-level line, printed only with `-v`.
macro_rules! debug {
    ($log:expr, $($arg:tt)*) => { chisel_core::log_debug!($log, $($arg)*) };
}

/// The server's default logger: Go's `server: ` lines on stderr, without debug lines.
pub(crate) fn stderr() -> chisel_core::log::Logger {
    chisel_core::log::Logger::new("server", false, None)
}

pub(crate) use debug;
pub(crate) use info;
