//! `ctx.audit` (decision 0016 §7; crs-h5u7): the extension says what happened; the core says
//! which session, who and which extension.
#![cfg(feature = "ext")]

use std::sync::{Arc, Mutex};

use chisel_core::ext::{
    AuditEvent, AuditOutcome, AuditSink, AuthMethod, Principal, RefusalCode, SessionCtx,
    SessionFacts,
};

/// What reached the sink: session, identity, extension, event.
type Entry = (u32, Option<String>, String, AuditEvent);

#[derive(Debug, Default)]
struct Recorded(Mutex<Vec<Entry>>);

impl AuditSink for Recorded {
    fn record(&self, session: u32, who: Option<&Principal>, extension: &str, event: &AuditEvent) {
        let who = who.map(|p| format!("{} {}", p.identity(), p.fingerprint()));
        let entry = (session, who, extension.to_owned(), event.clone());
        self.0.lock().unwrap().push(entry);
    }
}

fn ctx(sink: &Arc<Recorded>) -> SessionCtx {
    let alice = Principal::new("alice", "SHA256:a", "ssh-ed25519", AuthMethod::Key);
    SessionCtx::new(7, Some(alice), SessionFacts::new(None, 1)).with_audit(sink.clone(), "demo")
}

#[test]
fn the_core_attributes_an_audit_event_to_the_session_the_identity_and_the_extension() {
    let sink = Arc::new(Recorded::default());
    ctx(&sink).audit(
        AuditEvent::new("attach", AuditOutcome::Ok)
            .with_detail("tap0")
            .with_remote("10.0.0.1:80"),
    );
    let recorded = sink.0.lock().unwrap();
    let (session, who, extension, event) = &recorded[0];
    assert_eq!((*session, extension.as_str()), (7, "demo"));
    assert_eq!(who.as_deref(), Some("alice SHA256:a"));
    assert_eq!(event.op(), "attach");
    assert_eq!(event.outcome(), AuditOutcome::Ok);
    assert_eq!(event.detail(), Some("tap0"));
    assert_eq!(event.remote(), Some("10.0.0.1:80"));
}

/// An event is one log line and one JSON object: no text of an extension may start another.
#[test]
fn audit_text_is_cleaned_and_cut() {
    let event = AuditEvent::new("Not An Op\n", AuditOutcome::Refused(RefusalCode::Denied))
        .with_detail(format!("a\nb\u{1b}{}", "x".repeat(500)))
        .with_remote("r\r\nr");
    assert_eq!(event.op(), "invalid");
    assert_eq!(event.outcome(), AuditOutcome::Refused(RefusalCode::Denied));
    let detail = event.detail().unwrap();
    assert!(detail.starts_with("abx"), "{detail}");
    assert_eq!(detail.len(), 200);
    assert_eq!(event.remote(), Some("rr"));
}

/// A context no host gave a sink (a test's, say) audits to nowhere.
#[test]
fn without_a_sink_audit_does_nothing() {
    SessionCtx::new(1, None, SessionFacts::new(None, 1))
        .audit(AuditEvent::new("attach", AuditOutcome::Ok));
}

/// A context was unwind-safe in 0.4.0, and losing that breaks a caller's `catch_unwind`: the
/// sink and the counters a context holds must not take it away. Checked by compiling.
#[test]
fn a_context_stays_unwind_safe() {
    fn unwind_safe<T: std::panic::UnwindSafe + std::panic::RefUnwindSafe>() {}
    unwind_safe::<SessionCtx>();
}
