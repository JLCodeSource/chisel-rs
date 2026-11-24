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

/// Print one line to stderr at `level`.
pub fn emit(level: Level, prefix: &str, msg: fmt::Arguments<'_>) {
    let verbose = VERBOSE.load(Ordering::Relaxed);
    if let Some(line) = render(level, verbose, prefix, &msg.to_string()) {
        eprintln!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
