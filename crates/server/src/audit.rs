//! The audit (decisions 0011 §4 and 0016 §7): every mapping request, every policy-driven
//! teardown and every extension's audit event is logged at info, and with `--audit` (or its
//! alias `--mappings-audit`) also appended to a file as one JSON object per line.

use std::fmt;
use std::fs::File;
use std::io::Write;
use std::sync::Mutex;
#[cfg(feature = "ext")]
use std::{
    collections::HashMap,
    panic::AssertUnwindSafe,
    sync::Arc,
    time::{Duration, Instant},
};

#[cfg(feature = "ext")]
use chisel_core::ext::{AuditEvent, AuditOutcome, AuditSink, Principal, RefusalCode};
#[cfg(feature = "ext")]
use chisel_core::log::Logger;

#[cfg(feature = "ext")]
use crate::log::info;

/// What a mapping event was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Add,
    Remove,
    List,
    /// The server removed a mapping itself, after a policy reload.
    Teardown,
}

impl Op {
    fn name(self) -> &'static str {
        match self {
            Op::Add => "add",
            Op::Remove => "remove",
            Op::List => "list",
            Op::Teardown => "teardown",
        }
    }
}

/// How it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Done, with what happened (`bound 127.0.0.1:20080`, `3 connections closed`) or, for a
    /// teardown, why.
    Ok(Option<String>),
    /// Refused with a reply code (`denied`, `limit`, …) and its text.
    Refused { code: &'static str, text: String },
}

/// One audited mapping event. `Display` is its log line, after the session's prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Event {
    pub session: u64,
    pub identity: String,
    pub fingerprint: String,
    pub op: Op,
    pub id: Option<String>,
    pub remote: Option<String>,
    pub outcome: Outcome,
}

impl Event {
    fn result(&self) -> (&str, Option<&str>) {
        match &self.outcome {
            Outcome::Ok(detail) => ("ok", detail.as_deref()),
            Outcome::Refused { code, text } => (code, Some(text)),
        }
    }
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (result, reason) = self.result();
        if self.op == Op::Teardown {
            let id = self.id.as_deref().unwrap_or("?");
            write!(f, "mapping {id} of {} removed", self.identity)?;
            if let Some(reason) = reason {
                write!(f, " by {reason}")?;
            }
            return Ok(());
        }
        write!(f, "mapping {}", self.op.name())?;
        for part in [&self.id, &self.remote].into_iter().flatten() {
            write!(f, " {part}")?;
        }
        write!(f, " by {} ({}): {result}", self.identity, self.fingerprint)?;
        match (&self.outcome, reason) {
            (Outcome::Ok(_), Some(detail)) => write!(f, ", {detail}"),
            (Outcome::Refused { .. }, Some(text)) => write!(f, ": {text}"),
            _ => Ok(()),
        }
    }
}

/// The `--audit` file, opened for appending; rotation is the operator's.
#[derive(Debug)]
pub(crate) struct AuditFile {
    file: Mutex<File>,
}

impl AuditFile {
    /// Open (or create) `path` for appending; `Err` is the startup message.
    pub fn open(path: &str, what: &str) -> Result<AuditFile, String> {
        let file = chisel_core::fsperm::private_options()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| format!("Failed to open the {what} {path}: {e}"))?;
        Ok(AuditFile {
            file: Mutex::new(file),
        })
    }

    /// Append `event`, stamped `now`, as one line written whole.
    pub fn append(&self, event: &Event, now: jiff::Timestamp) -> std::io::Result<()> {
        let (result, reason) = event.result();
        self.write(&serde_json::json!({
            "time": crate::stamp::utc_millis(now),
            "session": event.session,
            "identity": event.identity,
            "fingerprint": event.fingerprint,
            "op": event.op.name(),
            "id": event.id,
            "remote": event.remote,
            "result": result,
            "reason": reason,
        }))
    }

    /// Append one JSON object as a line, written whole.
    fn write(&self, object: &serde_json::Value) -> std::io::Result<()> {
        let mut line = serde_json::to_vec(object)?;
        line.push(b'\n');
        let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
        file.write_all(&line)?;
        file.flush()
    }
}

/// How long an identical extension event is counted instead of written (the rule of 0013
/// §10 for repeats).
#[cfg(feature = "ext")]
const REPEAT_WINDOW: Duration = Duration::from_secs(60);

/// How many distinct events are remembered for that. Past it, new ones are all written.
#[cfg(feature = "ext")]
const REMEMBERED: usize = 1024;

/// What makes two extension events identical: everything but the session and the time.
#[cfg(feature = "ext")]
type Key = (
    Option<String>,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
);

/// Writes extensions' events: the attribution is the core's, an identical event within a
/// minute is only counted, and the count goes with the next one written.
#[cfg(feature = "ext")]
pub(crate) struct ExtAudit {
    /// Asserted unwind-safe because a `config.log` callback need not be, and every context
    /// holds this sink (see `AuditSink`). Sound: nothing here is left half-written by a panic
    /// in the callback. It is called with no lock held, and the logger is only read.
    log: AssertUnwindSafe<Logger>,
    file: Option<Arc<AuditFile>>,
    /// When each event was last written, and how many repeats were held back since.
    seen: Mutex<HashMap<Key, (Instant, u64)>>,
}

#[cfg(feature = "ext")]
impl ExtAudit {
    pub fn new(log: Logger, file: Option<Arc<AuditFile>>) -> ExtAudit {
        ExtAudit {
            log: AssertUnwindSafe(log),
            file,
            seen: Mutex::default(),
        }
    }

    /// Whether to write `key` now: `Some(n)` with the repeats held back since it was last
    /// written, `None` for a repeat within the window.
    fn admit(&self, key: Key, now: Instant) -> Option<u64> {
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((written, held)) = seen.get_mut(&key) {
            if now.duration_since(*written) < REPEAT_WINDOW {
                *held += 1;
                return None;
            }
            *written = now;
            return Some(std::mem::take(held));
        }
        if seen.len() >= REMEMBERED {
            seen.retain(|_, (written, _)| now.duration_since(*written) < REPEAT_WINDOW);
        }
        if seen.len() < REMEMBERED {
            seen.insert(key, (now, 0));
        }
        Some(0)
    }
}

#[cfg(feature = "ext")]
impl AuditSink for ExtAudit {
    fn record(
        &self,
        session: u32,
        principal: Option<&Principal>,
        extension: &str,
        event: &AuditEvent,
    ) {
        let identity = principal.map(|p| p.identity().to_owned());
        let fingerprint = principal.map(|p| p.fingerprint().to_owned());
        let result = match event.outcome() {
            AuditOutcome::Refused(code) => code_name(code),
            _ => "ok",
        };
        let key = (
            identity.clone(),
            extension.to_owned(),
            event.op().to_owned(),
            result.to_owned(),
            event.detail().map(str::to_owned),
            event.remote().map(str::to_owned),
        );
        let Some(repeated) = self.admit(key, Instant::now()) else {
            return;
        };
        let who = match (&identity, &fingerprint) {
            (Some(name), Some(key)) => format!("{name} ({key})"),
            _ => "a session without a key".to_owned(),
        };
        let mut line = format!("session#{session}: extension {extension}: {}", event.op());
        if let Some(remote) = event.remote() {
            line.push_str(&format!(" {remote}"));
        }
        line.push_str(&format!(" by {who}: {result}"));
        if let Some(detail) = event.detail() {
            line.push_str(&format!(": {detail}"));
        }
        if repeated > 0 {
            line.push_str(&format!(" ({repeated} repeats not logged)"));
        }
        info!(self.log, "{line}");
        let Some(file) = &self.file else {
            return;
        };
        let mut object = serde_json::json!({
            "time": crate::stamp::utc_millis(jiff::Timestamp::now()),
            "session": session,
            "identity": identity,
            "fingerprint": fingerprint,
            "ext": extension,
            "op": event.op(),
            "remote": event.remote(),
            "result": result,
            "reason": event.detail(),
        });
        if repeated > 0 {
            object["repeated"] = repeated.into();
        }
        if let Err(e) = file.write(&object) {
            info!(self.log, "Failed to write the audit file: {e}");
        }
    }
}

/// A refusal code as the audit and 0011's replies spell it.
#[cfg(feature = "ext")]
fn code_name(code: RefusalCode) -> &'static str {
    match code {
        RefusalCode::Denied => "denied",
        RefusalCode::Invalid => "invalid",
        RefusalCode::Limit => "limit",
        RefusalCode::Unavailable => "unavailable",
        _ => "internal",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alice(op: Op, id: Option<&str>, remote: Option<&str>, outcome: Outcome) -> Event {
        Event {
            session: 4,
            identity: "alice".into(),
            fingerprint: "SHA256:abc".into(),
            op,
            id: id.map(Into::into),
            remote: remote.map(Into::into),
            outcome,
        }
    }

    /// The log lines of 0011 §4 (the session logger adds `session#4: `).
    #[test]
    fn events_log_as_0011_shows_them() {
        let add = alice(
            Op::Add,
            Some("web"),
            Some("R:127.0.0.1:20080:localhost:3000"),
            Outcome::Ok(Some("bound 127.0.0.1:20080".into())),
        );
        assert_eq!(
            add.to_string(),
            "mapping add web R:127.0.0.1:20080:localhost:3000 by alice (SHA256:abc): ok, bound 127.0.0.1:20080"
        );
        let denied = alice(
            Op::Add,
            Some("db"),
            Some("5433:10.9.9.9:5432"),
            Outcome::Refused {
                code: "denied",
                text: "forward 10.9.9.9:5432 not allowed".into(),
            },
        );
        assert_eq!(
            denied.to_string(),
            "mapping add db 5433:10.9.9.9:5432 by alice (SHA256:abc): denied: forward 10.9.9.9:5432 not allowed"
        );
        let remove = alice(
            Op::Remove,
            Some("web"),
            None,
            Outcome::Ok(Some("3 connections closed".into())),
        );
        assert_eq!(
            remove.to_string(),
            "mapping remove web by alice (SHA256:abc): ok, 3 connections closed"
        );
        let list = alice(Op::List, None, None, Outcome::Ok(None));
        assert_eq!(list.to_string(), "mapping list by alice (SHA256:abc): ok");
        let teardown = alice(
            Op::Teardown,
            Some("web"),
            Some("R:127.0.0.1:20080:localhost:3000"),
            Outcome::Ok(Some(
                "policy reload: reverse bind 127.0.0.1:20080 no longer allowed".into(),
            )),
        );
        assert_eq!(
            teardown.to_string(),
            "mapping web of alice removed by policy reload: reverse bind 127.0.0.1:20080 no longer allowed"
        );
    }

    fn temp_path(tag: &str) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("chisel-audit-{tag}-{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    fn at(s: &str) -> jiff::Timestamp {
        s.parse().unwrap()
    }

    /// The audit file names identities and addresses: only its owner may read it.
    #[cfg(unix)]
    #[test]
    fn a_new_audit_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let path = temp_path("mode");
        AuditFile::open(path.to_str().unwrap(), "mappings audit file").unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_audit_file_gets_one_json_object_per_event() {
        let path = temp_path("json");
        let audit = AuditFile::open(path.to_str().unwrap(), "mappings audit file").unwrap();
        let denied = alice(
            Op::Add,
            Some("db"),
            Some("5433:10.9.9.9:5432"),
            Outcome::Refused {
                code: "denied",
                text: "forward 10.9.9.9:5432 not allowed".into(),
            },
        );
        audit
            .append(&denied, at("2026-12-05T10:00:00.250Z"))
            .unwrap();
        audit
            .append(
                &alice(Op::List, None, None, Outcome::Ok(None)),
                at("2026-12-05T10:00:01Z"),
            )
            .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<serde_json::Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(
            lines,
            [
                serde_json::json!({
                    "time": "2026-12-05T10:00:00.250Z", "session": 4, "identity": "alice",
                    "fingerprint": "SHA256:abc", "op": "add", "id": "db",
                    "remote": "5433:10.9.9.9:5432", "result": "denied",
                    "reason": "forward 10.9.9.9:5432 not allowed"
                }),
                serde_json::json!({
                    "time": "2026-12-05T10:00:01.000Z", "session": 4, "identity": "alice",
                    "fingerprint": "SHA256:abc", "op": "list", "id": null,
                    "remote": null, "result": "ok", "reason": null
                }),
            ]
        );
        assert!(text.ends_with('\n'));
        let _ = std::fs::remove_file(&path);
    }

    /// Append mode: a restarted server adds to the file, and rotation is the operator's.
    #[test]
    fn the_audit_file_is_appended_to() {
        let path = temp_path("append");
        std::fs::write(&path, "{\"earlier\":true}\n").unwrap();
        let list = alice(Op::List, None, None, Outcome::Ok(None));
        AuditFile::open(path.to_str().unwrap(), "mappings audit file")
            .unwrap()
            .append(&list, at("2026-12-05T10:00:00Z"))
            .unwrap();
        AuditFile::open(path.to_str().unwrap(), "mappings audit file")
            .unwrap()
            .append(&list, at("2026-12-05T10:00:01Z"))
            .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 3);
        assert!(text.starts_with("{\"earlier\":true}\n"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn an_audit_file_that_cannot_be_opened_is_an_error() {
        let dir = temp_path("dir");
        std::fs::create_dir_all(&dir).unwrap();
        let err = AuditFile::open(dir.to_str().unwrap(), "mappings audit file").unwrap_err();
        assert!(
            err.starts_with(&format!(
                "Failed to open the mappings audit file {}: ",
                dir.display()
            )),
            "{err}"
        );
        let _ = std::fs::remove_dir(&dir);
    }

    /// A repeat is held back for a minute, and the next one written carries the count.
    #[cfg(feature = "ext")]
    #[test]
    fn repeats_are_counted_and_go_with_the_next_event_after_the_window() {
        let audit = ExtAudit::new(crate::log::stderr(), None);
        let key = |op: &str| -> Key {
            let (ext, op, ok) = ("demo".into(), op.into(), "ok".into());
            (None, ext, op, ok, None, None)
        };
        let start = Instant::now();
        assert_eq!(audit.admit(key("a"), start), Some(0));
        assert_eq!(audit.admit(key("a"), start + REPEAT_WINDOW / 2), None);
        assert_eq!(audit.admit(key("a"), start + REPEAT_WINDOW / 2), None);
        // Another event is not a repeat of it.
        assert_eq!(audit.admit(key("b"), start), Some(0));
        assert_eq!(audit.admit(key("a"), start + REPEAT_WINDOW), Some(2));
        assert_eq!(audit.admit(key("a"), start + 3 * REPEAT_WINDOW), Some(0));
    }

    /// Past the memory's bound a new event is written every time; old ones make room.
    #[cfg(feature = "ext")]
    #[test]
    fn the_memory_of_events_is_bounded() {
        let audit = ExtAudit::new(crate::log::stderr(), None);
        let key = |n: usize| -> Key {
            let (ext, op, ok) = ("demo".into(), n.to_string(), "ok".into());
            (None, ext, op, ok, None, None)
        };
        let start = Instant::now();
        for n in 0..REMEMBERED {
            audit.admit(key(n), start);
        }
        assert_eq!(audit.admit(key(REMEMBERED), start), Some(0));
        assert_eq!(audit.admit(key(REMEMBERED), start), Some(0));
        let later = start + REPEAT_WINDOW;
        assert_eq!(audit.admit(key(REMEMBERED), later), Some(0));
        assert_eq!(audit.admit(key(REMEMBERED), later), None);
    }
}
