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
    use crate::test_keys;

    /// `text` in a fresh temporary file, removed when the guard drops.
    struct KeyFile(std::path::PathBuf);

    impl KeyFile {
        fn new(text: &str) -> KeyFile {
            static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "chisel-rs-identity-test-{}-{n}",
                std::process::id()
            ));
            std::fs::write(&path, text).unwrap();
            KeyFile(path)
        }

        fn path(&self) -> &str {
            self.0.to_str().unwrap()
        }
    }

    impl Drop for KeyFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn an_ed25519_key_file_loads() {
        let key = test_keys::ed25519();
        let file = KeyFile::new(&test_keys::openssh(&key));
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
        let file = KeyFile::new(&text);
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
        let path = KeyFile::new("").path().to_owned();
        let err = load(&path).unwrap_err();
        assert!(
            err.starts_with(&format!("failed to read client key {path}: ")),
            "{err}"
        );
    }

    #[test]
    fn text_that_is_not_a_key_is_refused() {
        let public = test_keys::ed25519().public_key().to_openssh().unwrap();
        let file = KeyFile::new(&public);
        let err = load(file.path()).unwrap_err();
        assert!(
            err.starts_with("client key is not an OpenSSH private key: "),
            "{err}"
        );
    }
}
