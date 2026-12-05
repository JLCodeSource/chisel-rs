//! The dynamic-mapping audit (decision 0011 §4): every mapping request and every
//! policy-driven teardown is logged at info, and with `--mappings-audit` also appended to a
//! file as one JSON object per line.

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

    fn at(s: &str) -> chrono::DateTime<chrono::Utc> {
        s.parse().unwrap()
    }

    #[test]
    fn the_audit_file_gets_one_json_object_per_event() {
        let path = temp_path("json");
        let audit = AuditFile::open(path.to_str().unwrap()).unwrap();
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
        AuditFile::open(path.to_str().unwrap())
            .unwrap()
            .append(&list, at("2026-12-05T10:00:00Z"))
            .unwrap();
        AuditFile::open(path.to_str().unwrap())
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
        let err = AuditFile::open(dir.to_str().unwrap()).unwrap_err();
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
