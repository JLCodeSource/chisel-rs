//! The server's log lines: `server: <message>` on stderr, like Go's `cio.Logger`.

/// One info-level line. Sub-loggers put their scope in the message (`users: ...`).
macro_rules! info {
    ($($arg:tt)*) => {
        eprintln!("server: {}", format_args!($($arg)*))
    };
}

pub(crate) use info;
