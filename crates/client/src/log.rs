//! The client's log lines: `client: <message>` on stderr, like Go's `cio.Logger`.

/// One info-level line.
macro_rules! info {
    ($($arg:tt)*) => { chisel_core::log_info!("client", $($arg)*) };
}

/// One debug-level line, printed only with `-v`.
macro_rules! debug {
    ($($arg:tt)*) => { chisel_core::log_debug!("client", $($arg)*) };
}

pub(crate) use debug;
pub(crate) use info;
