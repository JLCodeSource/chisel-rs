//! Go's `cio.Logger`: `<prefix>: <msg>` lines with an info level and a `-v` debug level.
//!
//! [`Level`], [`LogSink`] and [`Record`] are visible because `chisel_rs::log` re-exports them:
//! use them from there. The rest is internal, like everything else in this crate.

use std::fmt;
use std::sync::Arc;

/// Go's two log levels: `Infof` always prints, `Debugf` only with `-v`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Level {
    Info,
    Debug,
    /// One line of the `-v` HTTP request log (Go's jpillora/requestlog wrapper), in its own
    /// format and with no prefix.
    Request,
}

/// One log line of a handle, before it is written anywhere.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct Record<'a> {
    pub level: Level,
    /// The handle's prefix: `server` or `client`.
    pub prefix: &'a str,
    /// The text after the prefix, which may carry a sub-scope (`users: …`, `session#1: …`).
    pub message: &'a str,
}

impl Record<'_> {
    /// Go's text for the line, without the timestamp: `<prefix>: <message>`, or the message
    /// alone for a line with no prefix (Go's standard logger) and for a [`Level::Request`]
    /// record (the request-log line, which carries its own stamp).
    pub fn line(&self) -> String {
        match self.level {
            Level::Request => self.message.to_string(),
            _ if self.prefix.is_empty() => self.message.to_string(),
            _ => format!("{}: {}", self.prefix, self.message),
        }
    }
}

/// Where a handle's records go instead of stderr (Go's `Logger.SetOutput`). It receives that
/// handle's records only, debug ones only when the handle is verbose.
#[derive(Clone)]
pub struct LogSink(Arc<dyn Fn(&Record<'_>) + Send + Sync>);

impl LogSink {
    pub fn new(sink: impl Fn(&Record<'_>) + Send + Sync + 'static) -> LogSink {
        LogSink(Arc::new(sink))
    }
}

impl fmt::Debug for LogSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LogSink")
    }
}

/// A handle's logger (Go's `cio.Logger`): a prefix, a debug switch, and a destination. Cheap
/// to clone; everything that logs for a handle carries one.
#[doc(hidden)]
#[derive(Debug, Clone)]
pub struct Logger {
    prefix: &'static str,
    /// A sub-scope written at the start of every message (Go's `Fork`), if forked.
    scope: Option<std::sync::Arc<str>>,
    verbose: bool,
    sink: Option<LogSink>,
}

impl Logger {
    /// `sink: None` writes Go's stamped lines to stderr.
    pub fn new(prefix: &'static str, verbose: bool, sink: Option<LogSink>) -> Logger {
        Logger {
            prefix,
            scope: None,
            verbose,
            sink,
        }
    }

    /// Go's `Logger.Fork`: the same logger, with `scope` (for example `hop#1(a:8080)`) at the
    /// start of every message it emits, after any scope it already has.
    pub fn fork(&self, scope: impl fmt::Display) -> Logger {
        let scope = match &self.scope {
            Some(outer) => format!("{outer}: {scope}"),
            None => scope.to_string(),
        };
        Logger {
            scope: Some(scope.into()),
            ..self.clone()
        }
    }

    /// Whether debug lines (and the request log) are on.
    pub fn verbose(&self) -> bool {
        self.verbose
    }

    /// Hand `record` to the sink, or write it where Go would: a request-log line bare on
    /// stdout, any other line stamped on stderr.
    fn deliver(&self, record: &Record<'_>) {
        match &self.sink {
            Some(sink) => (sink.0)(record),
            None if record.level == Level::Request => println!("{}", record.line()),
            None => print_stamped(&record.line()),
        }
    }

    /// One info line with no prefix, like a line Go writes on its standard logger (for
    /// example `http: proxy error: …` from its reverse proxy). Always on, as in Go.
    pub fn unprefixed(&self, message: fmt::Arguments<'_>) {
        let message = message.to_string();
        let record = Record {
            level: Level::Info,
            prefix: "",
            message: &message,
        };
        self.deliver(&record);
    }

    /// One request-log line, only when verbose (Go wraps its handler in requestlog only with
    /// `-v`). Without a sink it goes to stdout bare, as requestlog prints it.
    pub fn request(&self, line: &str) {
        if !self.verbose {
            return;
        }
        let record = Record {
            level: Level::Request,
            prefix: self.prefix,
            message: line,
        };
        self.deliver(&record);
    }

    /// Log one line at `level`; a debug line only when verbose.
    pub fn emit(&self, level: Level, message: fmt::Arguments<'_>) {
        if level == Level::Debug && !self.verbose {
            return;
        }
        let message = match &self.scope {
            Some(scope) => format!("{scope}: {message}"),
            None => message.to_string(),
        };
        let record = Record {
            level,
            prefix: self.prefix,
            message: &message,
        };
        self.deliver(&record);
    }
}

/// One info-level line through `logger`.
///
/// Hidden: exported only so chisel-rs-server and chisel-rs-client can use it; not chisel_rs API.
#[doc(hidden)]
#[macro_export]
macro_rules! log_info {
    ($logger:expr, $($arg:tt)*) => {
        $logger.emit($crate::log::Level::Info, format_args!($($arg)*))
    };
}

/// One debug-level line through `logger`, written only when it is verbose.
///
/// Hidden: exported only so chisel-rs-server and chisel-rs-client can use it; not chisel_rs API.
#[doc(hidden)]
#[macro_export]
macro_rules! log_debug {
    ($logger:expr, $($arg:tt)*) => {
        $logger.emit($crate::log::Level::Debug, format_args!($($arg)*))
    };
}

/// Go's `log.Ldate|log.Ltime` stamp for local time `now`.
#[doc(hidden)]
pub fn timestamp(now: chrono::NaiveDateTime) -> String {
    now.format("%Y/%m/%d %H:%M:%S").to_string()
}

/// Print `line` to stderr with Go's timestamp, as `log.Print` does.
#[doc(hidden)]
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

    /// A logger whose records land in the returned list, as `Record::line` text.
    fn captured(
        prefix: &'static str,
        verbose: bool,
    ) -> (Logger, Arc<std::sync::Mutex<Vec<String>>>) {
        let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = lines.clone();
        let sink = LogSink::new(move |r: &Record<'_>| kept.lock().unwrap().push(r.line()));
        (Logger::new(prefix, verbose, Some(sink)), lines)
    }

    #[test]
    fn info_lines_are_always_rendered_with_their_prefix() {
        let (log, lines) = captured("server", false);
        crate::log_info!(log, "Listening");
        assert_eq!(*lines.lock().unwrap(), ["server: Listening"]);
    }

    #[test]
    fn debug_lines_need_verbose() {
        let (quiet, quiet_lines) = captured("client", false);
        crate::log_debug!(quiet, "Sending config");
        assert!(quiet_lines.lock().unwrap().is_empty());
        let (loud, loud_lines) = captured("client", true);
        crate::log_debug!(loud, "Sending config");
        assert_eq!(*loud_lines.lock().unwrap(), ["client: Sending config"]);
    }
}
