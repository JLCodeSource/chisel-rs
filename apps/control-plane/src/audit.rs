//! The per-tenant audit chain (decision 0023 §9): each row carries the SHA-256 of the previous
//! row of its tenant, so a gap or an edit is visible to an auditor who exports the chain. Rows
//! cut off the end leave a shorter chain that still verifies: only a head the auditor pinned
//! earlier ([`head`]) shows them.

use crate::data::{AuditEvent, AuditRow};
use crate::ids::sha256_hex;

/// The `prev_hash` of a tenant's first row.
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// The chain's head: the last row's `seq` and `hash`, or `(0, GENESIS)` for an empty chain.
pub fn head(rows: &[AuditRow]) -> (u64, &str) {
    rows.last()
        .map_or((0, GENESIS), |row| (row.seq, row.hash.as_str()))
}

/// The hash of a row: SHA-256 over its fields and the previous row's hash.
pub fn row_hash(prev_hash: &str, seq: u64, at: u64, event: &AuditEvent) -> String {
    // A JSON array: unambiguous whatever the fields hold.
    let fields = serde_json::json!([
        prev_hash,
        seq,
        at,
        event.actor,
        event.action,
        event.object,
        event.source,
        event.result,
    ]);
    sha256_hex(fields.to_string().as_bytes())
}

/// Checks a tenant's exported chain; `Err(seq)` names the first row that does not follow.
pub fn verify(rows: &[AuditRow]) -> Result<(), u64> {
    let mut prev = GENESIS;
    for (row, seq) in rows.iter().zip(1..) {
        let follows = row.seq == seq && row.prev_hash == prev;
        if !follows || row.hash != row_hash(prev, row.seq, row.at, &row.event) {
            return Err(row.seq);
        }
        prev = &row.hash;
    }
    Ok(())
}
