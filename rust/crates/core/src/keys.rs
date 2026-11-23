//! Key derivation, bit-compatible with Go's `share/ccrypto`.

/// An ECDSA P-256 private key.
pub struct PrivateKey {
    scalar: [u8; 32],
}

/// First `len` bytes of Go's `NewDetermRand(seed)` stream.
pub fn determ_rand(_seed: &[u8], _len: usize) -> Vec<u8> {
    todo!()
}

impl PrivateKey {
    /// Deterministic key for a non-empty seed (Go `GenerateKeyGo119`).
    pub fn from_seed(_seed: &[u8]) -> PrivateKey {
        todo!()
    }
    pub fn scalar_bytes(&self) -> [u8; 32] {
        self.scalar
    }
    /// Uncompressed SEC1 point.
    pub fn public_point(&self) -> [u8; 65] {
        todo!()
    }
    /// `-----BEGIN EC PRIVATE KEY-----` PEM, trailing newline.
    pub fn pem(&self) -> String {
        todo!()
    }
    /// `ck-` + unpadded base64 of the SEC1 DER.
    pub fn chisel_key(&self) -> String {
        todo!()
    }
    /// ssh `authorized_keys` line, no newline.
    pub fn public_key(&self) -> String {
        todo!()
    }
    /// Base64 SHA-256 of the ssh public key blob.
    pub fn fingerprint(&self) -> String {
        todo!()
    }
}
