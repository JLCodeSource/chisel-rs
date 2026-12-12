//! Sign-in by SSH key or OpenSSH user certificate (decision 0023 §4 items 1 and 3).
//!
//! The CLI asks for a challenge (a random nonce, the service's name and the time), signs it with
//! SSHSIG in the namespace `chisel-control-login@<domain>`, so it can never be replayed as a
//! bundle, a release or anything else, and trades it for a session token. A challenge is used
//! once and lives [`CHALLENGE_TTL`] seconds.

use ssh_key::PrivateKey;

use crate::data::LoginRecord;

/// How long a challenge may be answered, in seconds (threat model §4.19: a 60-second window).
pub const CHALLENGE_TTL: u64 = 60;

/// The SSHSIG namespace of a sign-in under the extension `domain`.
pub fn namespace(domain: &str) -> String {
    format!("chisel-control-login@{domain}")
}

/// The text a CLI signs.
pub fn challenge_text(origin: &str, tenant: &str, operator: &str, nonce: &str, time: u64) -> String {
    let _ = (origin, tenant, operator, nonce, time);
    todo!()
}

/// The CLI's half: an armored SSHSIG of `challenge` by `key`.
pub fn sign(key: &PrivateKey, domain: &str, challenge: &str) -> ssh_key::Result<String> {
    let _ = (key, domain, challenge);
    todo!()
}

/// Why a sign-in was refused. The API answers every one the same way, so a refusal says
/// nothing about whether a tenant, an operator or a key exists; the audit keeps the reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The challenge is unknown, used, or older than [`CHALLENGE_TTL`].
    Challenge,
    /// The signature does not parse, is in another namespace, or does not verify.
    Signature,
    /// The signing key is neither registered to the operator nor certified for them.
    Key,
    /// The certificate is not a user certificate, is not valid now, or is not signed by one of
    /// the tenant's CAs.
    Certificate,
    /// The certificate does not name `<tenant>/<operator>` among its principals.
    Principal,
    /// The certificate's key id is revoked.
    Revoked,
    /// The certificate has a critical option the service does not enforce.
    CriticalOption,
}

impl Refusal {
    /// The reason, as the audit writes it.
    pub fn code(self) -> &'static str {
        match self {
            Refusal::Challenge => "challenge",
            Refusal::Signature => "signature",
            Refusal::Key => "key",
            Refusal::Certificate => "certificate",
            Refusal::Principal => "principal",
            Refusal::Revoked => "revoked",
            Refusal::CriticalOption => "critical-option",
        }
    }
}

/// Checks a signed challenge for the record's operator; the credential that signed them in,
/// for the audit (`key SHA256:…` or `certificate SHA256:… id …`).
pub fn check(
    record: &LoginRecord,
    tenant: &str,
    domain: &str,
    message: &str,
    signature: &str,
    certificate: Option<&str>,
    now: u64,
) -> Result<String, Refusal> {
    let _ = (record, tenant, domain, message, signature, certificate, now);
    todo!()
}
