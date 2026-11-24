//! The server's log lines: `server: <message>` on stderr, like Go's `cio.Logger`.

/// One info-level line. Sub-loggers put their scope in the message (`users: ...`).
macro_rules! info {
    ($($arg:tt)*) => { chisel_core::log_info!("server", $($arg)*) };
}

/// One debug-level line, printed only with `-v`.
macro_rules! debug {
    ($($arg:tt)*) => { chisel_core::log_debug!("server", $($arg)*) };
}

pub(crate) use debug;
pub(crate) use info;
