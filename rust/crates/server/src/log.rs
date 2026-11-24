//! The server's log lines: `server: <message>` on stderr, like Go's `cio.Logger`.

/// One info-level line. Sub-loggers put their scope in the message (`users: ...`).
macro_rules! info {
    ($($arg:tt)*) => {
        chisel_core::log::emit(chisel_core::log::Level::Info, "server", format_args!($($arg)*))
    };
}

/// One debug-level line, printed only with `-v`.
macro_rules! debug {
    ($($arg:tt)*) => {
        chisel_core::log::emit(chisel_core::log::Level::Debug, "server", format_args!($($arg)*))
    };
}

pub(crate) use debug;
pub(crate) use info;
