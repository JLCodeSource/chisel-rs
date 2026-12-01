//! Go's `cio.Logger`: `<prefix>: <msg>` lines with an info level and a `-v` debug level.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

/// Go's two log levels: `Infof` always prints, `Debugf` only with `-v`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Debug,
}

static VERBOSE: AtomicBool = AtomicBool::new(false);

/// Turn `-v` on or off for the whole process (Go sets `Debug` on the root logger).
pub fn set_verbose(on: bool) {
    VERBOSE.store(on, Ordering::Relaxed);
}

/// The line to print, or `None` when its level is switched off.
pub fn render(level: Level, verbose: bool, prefix: &str, msg: &str) -> Option<String> {
    match level {
        Level::Debug if !verbose => None,
        _ => Some(format!("{prefix}: {msg}")),
    }
}

/// One info-level line under `prefix` (`server`, `client`).
#[macro_export]
macro_rules! log_info {
    ($prefix:expr, $($arg:tt)*) => {
        $crate::log::emit($crate::log::Level::Info, $prefix, format_args!($($arg)*))
    };
}

/// One debug-level line under `prefix`, printed only with `-v`.
#[macro_export]
macro_rules! log_debug {
    ($prefix:expr, $($arg:tt)*) => {
        $crate::log::emit($crate::log::Level::Debug, $prefix, format_args!($($arg)*))
    };
}

/// Go's `log.Ldate|log.Ltime` stamp for local time `now`.
pub fn timestamp(now: chrono::NaiveDateTime) -> String {
    now.format("%Y/%m/%d %H:%M:%S").to_string()
}

/// Print one line to stderr at `level`, stamped like Go's `log.Printf`.
pub fn emit(level: Level, prefix: &str, msg: fmt::Arguments<'_>) {
    let verbose = VERBOSE.load(Ordering::Relaxed);
    if let Some(line) = render(level, verbose, prefix, &msg.to_string()) {
        print_stamped(&line);
    }
}

/// Print `line` to stderr with Go's timestamp, as `log.Print` does.
pub fn print_stamped(line: &str) {
    eprintln!("{} {line}", timestamp(chrono::Local::now().naive_local()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_matches_gos_date_and_time_flags() {
        let now = chrono::NaiveDate::from_ymd_opt(2026, 1, 2)
            .unwrap()
            .and_hms_opt(3, 4, 5)
            .unwrap();
        assert_eq!(timestamp(now), "2026/01/02 03:04:05");
    }

    #[test]
    fn info_lines_are_always_rendered_with_their_prefix() {
        assert_eq!(
            render(Level::Info, false, "server", "Listening"),
            Some("server: Listening".to_string())
        );
    }

    #[test]
    fn debug_lines_need_verbose() {
        assert_eq!(
            render(Level::Debug, false, "client", "Sending config"),
            None
        );
        assert_eq!(
            render(Level::Debug, true, "client", "Sending config"),
            Some("client: Sending config".to_string())
        );
    }
}
