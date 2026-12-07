//! Keys and passwords made up at run time, for chisel-rs's own tests: no key material or
//! credential is written into the source. Never published (`publish = false`).
#![forbid(unsafe_code)]

pub use russh::keys::ssh_key::PrivateKey;
use russh::keys::ssh_key::private::{Ed25519Keypair, KeypairData, SkEd25519};
use russh::keys::ssh_key::{Cipher, Kdf, LineEnding, public};

/// A fresh unencrypted ed25519 key, the kind `--identity` takes.
pub fn ed25519() -> PrivateKey {
    let mut key = PrivateKey::from(Ed25519Keypair::from_seed(&random_bytes()));
    key.set_comment("chisel-rs test key");
    key
}

/// `key` in the OpenSSH private key format, as a file or `CHISEL_IDENTITY` holds it.
pub fn openssh(key: &PrivateKey) -> String {
    key.to_openssh(LineEnding::LF).expect("encodes").to_string()
}

/// A fresh ed25519 key encrypted with a made-up passphrase, which `--identity` refuses.
pub fn encrypted_ed25519() -> PrivateKey {
    let kdf = Kdf::Bcrypt {
        salt: random_bytes().to_vec(),
        // The fewest rounds: the test only needs the key to be encrypted.
        rounds: 1,
    };
    ed25519()
        .encrypt_with(Cipher::Aes256Ctr, kdf, 0, password())
        .expect("encrypts")
}

/// A fresh FIDO security key (`sk-ssh-ed25519@openssh.com`): a type `--identity` refuses.
pub fn security_key() -> PrivateKey {
    let public = *ed25519()
        .public_key()
        .key_data()
        .ed25519()
        .expect("ed25519");
    let sk = SkEd25519::new(public::SkEd25519::new(public, "ssh:"), 0, random_bytes())
        .expect("a short key handle");
    PrivateKey::new(KeypairData::SkEd25519(sk), "chisel-rs test key").expect("a key")
}

/// `contents` in a new file private to its owner, as a real key file is.
fn write_private(path: &std::path::Path, contents: &str) {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(path)
        .and_then(|mut f| f.write_all(contents.as_bytes()))
        .expect("temporary file");
}

/// A file in a fresh directory under the temporary directory, removed with its directory
/// when dropped.
pub struct TempFile(std::path::PathBuf);

impl TempFile {
    /// `contents` in a file called `name`.
    pub fn new(name: &str, contents: &str) -> TempFile {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "chisel-rs-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("temporary directory");
        let path = dir.join(name);
        write_private(&path, contents);
        TempFile(path)
    }

    /// The file's path.
    pub fn path(&self) -> &str {
        self.0.to_str().expect("a UTF-8 temporary path")
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if let Some(dir) = self.0.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// A password made up at run time, different on every call.
pub fn password() -> String {
    random_bytes().iter().map(u8::to_string).collect()
}

/// 32 bytes from std's randomly keyed hasher: enough for a test key, with no extra
/// dependency.
fn random_bytes() -> [u8; 32] {
    use std::hash::BuildHasher;
    let state = std::collections::hash_map::RandomState::new();
    let mut bytes = [0u8; 32];
    for (i, chunk) in bytes.chunks_mut(8).enumerate() {
        chunk.copy_from_slice(&state.hash_one(i).to_le_bytes());
    }
    bytes
}
