//! The audit (decisions 0011 §4 and 0016 §7): every mapping request, every policy-driven
//! teardown and every extension's audit event is logged at info, and with `--audit` (or its
//! alias `--mappings-audit`) also appended to a file as one JSON object per line.

use std::fmt;
use std::fs::File;
use std::io::Write;
use std::sync::Mutex;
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

/// Extensions' events (0016 §7) share the file; this stamps the time on each.
#[cfg(feature = "ext")]
impl chisel_core::ext::AuditWriter for AuditFile {
    fn write(&self, mut object: serde_json::Value) -> std::io::Result<()> {
        object["time"] = crate::stamp::utc_millis(jiff::Timestamp::now()).into();
        AuditFile::write(self, &object)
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
}
