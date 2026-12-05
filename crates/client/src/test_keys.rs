//! Client keys and passwords made up at run time, for tests only: no key material or
//! credential is written into the source. Not part of any API.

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
