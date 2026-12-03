//! The client's log lines: `client: <message>` on stderr, like Go's `cio.Logger`.

/// One info-level line.
macro_rules! info {
    ($log:expr, $($arg:tt)*) => { chisel_core::log_info!($log, $($arg)*) };
}

/// One debug-level line, printed only with `-v`.
macro_rules! debug {
    ($log:expr, $($arg:tt)*) => { chisel_core::log_debug!($log, $($arg)*) };
}

/// The client's default logger: Go's `client: ` lines on stderr, without debug lines.
pub(crate) fn stderr() -> &'static chisel_core::log::Logger {
    static STDERR: std::sync::LazyLock<chisel_core::log::Logger> =
        std::sync::LazyLock::new(|| chisel_core::log::Logger::new("client", false, None));
    &STDERR
}

pub(crate) use debug;
pub(crate) use info;
