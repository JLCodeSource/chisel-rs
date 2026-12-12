//! Sign-in by SSH key or OpenSSH user certificate (decision 0023 §4 items 1 and 3).
//!
//! The CLI asks for a challenge (a random nonce, the service's name and the time), signs it with
//! SSHSIG in the namespace `chisel-control-login@<domain>`, so it can never be replayed as a
//! bundle, a release or anything else, and trades it for a session token. A challenge is used
//! once and lives [`CHALLENGE_TTL`] seconds.

use ssh_key::certificate::CertType;
use ssh_key::{Certificate, Fingerprint, HashAlg, LineEnding, PrivateKey, PublicKey, SshSig};

use crate::data::{Certified, LoginRecord};

/// How long a challenge may be answered, in seconds (threat model §4.19: a 60-second window).
pub const CHALLENGE_TTL: u64 = 60;

/// The SSHSIG namespace of a sign-in under the extension `domain`.
pub fn namespace(domain: &str) -> String {
    format!("chisel-control-login@{domain}")
}

/// The text a CLI signs.
pub fn challenge_text(
    origin: &str,
    tenant: &str,
    operator: &str,
    nonce: &str,
    time: u64,
) -> String {
    format!(
        "chisel-control-login\nservice: {origin}\ntenant: {tenant}\noperator: {operator}\n\
         nonce: {nonce}\ntime: {time}\n"
    )
}

/// The CLI's half: an armored SSHSIG of `challenge` by `key`.
pub fn sign(key: &PrivateKey, domain: &str, challenge: &str) -> ssh_key::Result<String> {
    key.sign(&namespace(domain), HashAlg::Sha512, challenge.as_bytes())?
        .to_pem(LineEnding::LF)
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

/// The credential that signed an operator in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credential {
    /// For the audit: `key SHA256:…` or `certificate SHA256:… id …`.
    pub description: String,
    /// The certificate, when it was one.
    pub certified: Option<Certified>,
}

/// Checks a signed challenge for the record's operator; the credential that signed them in.
pub fn check(
    record: &LoginRecord,
    tenant: &str,
    domain: &str,
    message: &str,
    signature: &str,
    certificate: Option<&str>,
    now: u64,
) -> Result<Credential, Refusal> {
    let sig = SshSig::from_pem(signature).map_err(|_| Refusal::Signature)?;
    let ns = namespace(domain);
    let signer = PublicKey::new(sig.public_key().clone(), "");
    if sig.namespace() != ns || signer.verify(&ns, message.as_bytes(), &sig).is_err() {
        return Err(Refusal::Signature);
    }
    let fingerprint = signer.fingerprint(HashAlg::Sha256);
    let Some(certificate) = certificate else {
        let registered = signer
            .to_openssh()
            .is_ok_and(|k| record.operator().keys.contains(&k));
        return if registered {
            Ok(Credential {
                description: format!("key {fingerprint}"),
                certified: None,
            })
        } else {
            Err(Refusal::Key)
        };
    };
    let cert = Certificate::from_openssh(certificate.trim()).map_err(|_| Refusal::Certificate)?;
    if cert.public_key() != sig.public_key() {
        return Err(Refusal::Key);
    }
    let cas: Vec<Fingerprint> = record
        .cas()
        .iter()
        .filter_map(|ca| PublicKey::from_openssh(ca).ok())
        .map(|ca| ca.fingerprint(HashAlg::Sha256))
        .collect();
    if cert.cert_type() != CertType::User || cert.validate_at(now, &cas).is_err() {
        return Err(Refusal::Certificate);
    }
    // OpenSSH reads no principals as "any principal": never here.
    let principal = format!("{tenant}/{}", record.operator().name);
    if !cert.valid_principals().contains(&principal) {
        return Err(Refusal::Principal);
    }
    if !cert.critical_options().is_empty() {
        return Err(Refusal::CriticalOption);
    }
    if record
        .revoked_key_ids()
        .iter()
        .any(|id| id == cert.key_id())
    {
        return Err(Refusal::Revoked);
    }
    let ca = PublicKey::new(cert.signature_key().clone(), "").fingerprint(HashAlg::Sha256);
    Ok(Credential {
        description: format!("certificate {fingerprint} id {}", cert.key_id()),
        certified: Some(Certified {
            key_id: cert.key_id().to_owned(),
            ca: ca.to_string(),
        }),
    })
}
