//! Audit from an extension (decision 0016 §7): the extension says what happened, and the core
//! adds which session, who and which extension, so no extension can write a line in another
//! identity's name.

use std::sync::Arc;

use super::{Principal, RefusalCode, is_identifier};

/// The most bytes of an event's detail or remote.
const TEXT_MAX: usize = 200;

/// How an audited operation ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AuditOutcome {
    Ok,
    Refused(RefusalCode),
}

/// What an extension audits. Neither text may quote a secret or another identity.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AuditEvent {
    op: String,
    outcome: AuditOutcome,
    detail: Option<String>,
    remote: Option<String>,
}

impl AuditEvent {
    /// `op` is a short lowercase word the extension picks (`attach`, `refused`); anything else
    /// is recorded as `invalid`.
    pub fn new(op: &str, outcome: AuditOutcome) -> AuditEvent {
        AuditEvent {
            op: if is_identifier(op) { op } else { "invalid" }.to_owned(),
            outcome,
            detail: None,
            remote: None,
        }
    }

    /// Why, or what happened: stripped of control characters and cut to 200 bytes.
    #[must_use]
    pub fn with_detail(mut self, detail: impl AsRef<str>) -> AuditEvent {
        self.detail = Some(clean(detail.as_ref()));
        self
    }

    /// What the operation was about, such as a destination: cleaned like the detail.
    #[must_use]
    pub fn with_remote(mut self, remote: impl AsRef<str>) -> AuditEvent {
        self.remote = Some(clean(remote.as_ref()));
        self
    }

    pub fn op(&self) -> &str {
        &self.op
    }

    pub fn outcome(&self) -> AuditOutcome {
        self.outcome
    }

    pub fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }

    pub fn remote(&self) -> Option<&str> {
        self.remote.as_deref()
    }
}

fn clean(text: &str) -> String {
    let mut clean = String::new();
    for c in text.chars().filter(|c| !c.is_control()) {
        if clean.len() + c.len_utf8() > TEXT_MAX {
            break;
        }
        clean.push(c);
    }
    clean
}

/// Where a host writes audit events.
#[doc(hidden)]
pub trait AuditSink: Send + Sync {
    fn record(
        &self,
        session: u32,
        principal: Option<&Principal>,
        extension: &str,
        event: &AuditEvent,
    );
}

/// A context's sink and the extension it speaks for.
#[derive(Clone)]
pub(super) struct Auditor {
    pub(super) sink: Arc<dyn AuditSink>,
    pub(super) extension: Arc<str>,
}

impl std::fmt::Debug for Auditor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Auditor")
    }
}
