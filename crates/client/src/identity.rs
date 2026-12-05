//! The client's key identity (decision 0006 §1, §3): an unencrypted OpenSSH ed25519 private
//! key, from a file or given inline.

use std::sync::Arc;

use russh::keys::ssh_key::{Algorithm, PrivateKey};

/// How an inline key starts; anything else is a path (decision 0006 §3).
const INLINE_HEADER: &str = "-----BEGIN OPENSSH PRIVATE KEY-----";

/// The client key in `value`: the key itself when it starts with the OpenSSH header,
/// otherwise the path of a file holding it. Only unencrypted ed25519 keys are supported.
pub(crate) fn load(value: &str) -> Result<Arc<PrivateKey>, String> {
    let text = if value.starts_with(INLINE_HEADER) {
        value.to_owned()
    } else {
        std::fs::read_to_string(value)
            .map_err(|e| format!("failed to read client key {value}: {e}"))?
    };
    let key = PrivateKey::from_openssh(text.trim())
        .map_err(|e| format!("client key is not an OpenSSH private key: {e}"))?;
    if key.is_encrypted() {
        return Err("client key is encrypted: not supported".into());
    }
    if key.algorithm() != Algorithm::Ed25519 {
        return Err(format!(
            "client key type {} is not supported: use an ed25519 key",
            key.algorithm()
        ));
    }
    Ok(Arc::new(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ED25519: &str = include_str!("../tests/keys/ed25519");
    const ED25519_PUB: &str = include_str!("../tests/keys/ed25519.pub");
    const ENCRYPTED: &str = include_str!("../tests/keys/ed25519-encrypted");
    const ECDSA: &str = include_str!("../tests/keys/ecdsa");

    fn key_path(name: &str) -> String {
        format!("{}/tests/keys/{name}", env!("CARGO_MANIFEST_DIR"))
    }

    /// An OpenSSH public key line without its comment.
    fn without_comment(line: &str) -> String {
        line.split_whitespace()
            .take(2)
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn public_line(key: &russh::keys::PrivateKey) -> String {
        without_comment(&key.public_key().to_openssh().unwrap())
    }

    fn expected_public() -> String {
        without_comment(ED25519_PUB)
    }

    #[test]
    fn an_ed25519_key_file_loads() {
        let key = load(&key_path("ed25519")).unwrap();
        assert_eq!(public_line(&key), expected_public());
    }

    /// `CHISEL_IDENTITY` may hold the key itself (decision 0006 §3).
    #[test]
    fn an_inline_ed25519_key_loads() {
        let key = load(ED25519).unwrap();
        assert_eq!(public_line(&key), expected_public());
    }

    #[test]
    fn an_encrypted_key_is_not_supported() {
        assert_eq!(
            load(&key_path("ed25519-encrypted")).unwrap_err(),
            "client key is encrypted: not supported"
        );
        assert_eq!(
            load(ENCRYPTED).unwrap_err(),
            "client key is encrypted: not supported"
        );
    }

    #[test]
    fn another_key_type_is_named_in_the_error() {
        assert_eq!(
            load(ECDSA).unwrap_err(),
            "client key type ecdsa-sha2-nistp256 is not supported: use an ed25519 key"
        );
    }

    #[test]
    fn a_missing_file_names_the_path() {
        let path = key_path("missing");
        let err = load(&path).unwrap_err();
        assert!(
            err.starts_with(&format!("failed to read client key {path}: ")),
            "{err}"
        );
    }

    #[test]
    fn text_that_is_not_a_key_is_refused() {
        let err = load(&key_path("ed25519.pub")).unwrap_err();
        assert!(
            err.starts_with("client key is not an OpenSSH private key: "),
            "{err}"
        );
    }
}
