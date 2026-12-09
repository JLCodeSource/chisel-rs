//! The client's key identity (decision 0006 §1, §3): an unencrypted OpenSSH ed25519 private
//! key, from a file or given inline.

use std::sync::Arc;

use chisel_core::log::Logger;
use russh::keys::ssh_key::{Algorithm, PrivateKey};

use crate::reload::Reloaded;

/// How an inline key starts; anything else is a path (decision 0006 §3).
const INLINE_HEADER: &str = "-----BEGIN OPENSSH PRIVATE KEY-----";

/// The client key in `value`, read again when its file changes (crs-3j2z): an inline key has
/// no file and never changes.
pub(crate) fn reloaded(value: &str, log: Logger) -> Result<Reloaded<PrivateKey>, String> {
    if value.starts_with(INLINE_HEADER) {
        return load(value).map(|key| Reloaded::fixed("identity key", key, log));
    }
    let path = value.to_owned();
    Reloaded::new("identity key", vec![path.clone()], log, move || load(&path))
}

/// The client key in `value`: the key itself when it starts with the OpenSSH header,
/// otherwise the path of a file holding it. Only unencrypted ed25519 keys are supported.
pub(crate) fn load(value: &str) -> Result<Arc<PrivateKey>, String> {
    let text = if value.starts_with(INLINE_HEADER) {
        value.to_owned()
    } else {
        chisel_core::fsperm::require_private_key(value)?;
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
    use chisel_test_keys as test_keys;

    use chisel_test_keys::TempFile;

    fn key_file(text: &str) -> TempFile {
        TempFile::new("id_ed25519", text)
    }

    /// An extension, so stricter than Go: a key file others can read is an error (T-ID-4).
    #[cfg(unix)]
    #[test]
    fn a_key_file_open_to_group_or_others_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let key = test_keys::ed25519();
        let file = key_file(&test_keys::openssh(&key));
        std::fs::set_permissions(file.path(), std::fs::Permissions::from_mode(0o644)).unwrap();
        let err = load(file.path()).unwrap_err();
        assert!(
            err.starts_with(&format!(
                "client key {} is accessible by group or others",
                file.path()
            )),
            "{err}"
        );
        assert!(err.contains("chmod 600"), "{err}");
        std::fs::set_permissions(file.path(), std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(load(file.path()).unwrap().public_key(), key.public_key());
        // An inline key has no file to check.
        assert!(load(&test_keys::openssh(&key)).is_ok());
    }

    #[test]
    fn an_ed25519_key_file_loads() {
        let key = test_keys::ed25519();
        let file = key_file(&test_keys::openssh(&key));
        assert_eq!(load(file.path()).unwrap().public_key(), key.public_key());
    }

    /// `CHISEL_IDENTITY` may hold the key itself (decision 0006 §3).
    #[test]
    fn an_inline_ed25519_key_loads() {
        let key = test_keys::ed25519();
        let loaded = load(&test_keys::openssh(&key)).unwrap();
        assert_eq!(loaded.public_key(), key.public_key());
    }

    #[test]
    fn an_encrypted_key_is_not_supported() {
        let text = test_keys::openssh(&test_keys::encrypted_ed25519());
        let file = key_file(&text);
        for value in [file.path(), &text] {
            assert_eq!(
                load(value).unwrap_err(),
                "client key is encrypted: not supported"
            );
        }
    }

    #[test]
    fn another_key_type_is_named_in_the_error() {
        assert_eq!(
            load(&test_keys::openssh(&test_keys::security_key())).unwrap_err(),
            "client key type sk-ssh-ed25519@openssh.com is not supported: use an ed25519 key"
        );
    }

    #[test]
    fn a_missing_file_names_the_path() {
        let path = key_file("").path().to_owned();
        let err = load(&path).unwrap_err();
        assert!(
            err.starts_with(&format!("failed to read client key {path}: ")),
            "{err}"
        );
    }

    #[test]
    fn text_that_is_not_a_key_is_refused() {
        let public = test_keys::ed25519().public_key().to_openssh().unwrap();
        let file = key_file(&public);
        let err = load(file.path()).unwrap_err();
        assert!(
            err.starts_with("client key is not an OpenSSH private key: "),
            "{err}"
        );
    }
}
