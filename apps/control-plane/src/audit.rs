//! The per-tenant audit chain (decision 0023 §9): each row carries the SHA-256 of the previous
//! row of its tenant, so a gap or an edit is visible to an auditor who exports the chain.

use crate::data::{AuditEvent, AuditRow};

/// The `prev_hash` of a tenant's first row.
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// The hash of a row: SHA-256 over its fields and the previous row's hash.
pub fn row_hash(prev_hash: &str, seq: u64, at: u64, event: &AuditEvent) -> String {
    let _ = (prev_hash, seq, at, event);
    todo!()
}

/// Checks a tenant's exported chain; `Err(seq)` names the first row that does not follow.
pub fn verify(rows: &[AuditRow]) -> Result<(), u64> {
    let _ = rows;
    todo!()
}
