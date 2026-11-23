//! Key derivation, bit-compatible with Go's `share/ccrypto`.

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use sha2::{Digest, Sha256, Sha512};

const DETERM_RAND_ITER: usize = 2048;
const CHISEL_KEY_PREFIX: &str = "ck-";
const SSH_KEY_TYPE: &str = "ecdsa-sha2-nistp256";
/// SEC1 ECPrivateKey DER up to the scalar: SEQUENCE(119), version 1, OCTET STRING(32).
const DER_PREFIX: [u8; 7] = [0x30, 0x77, 0x02, 0x01, 0x01, 0x04, 0x20];
/// Between scalar and point: `[0]` OID prime256v1, then `[1]` BIT STRING(66) with no unused bits.
const DER_CURVE_AND_PUBLIC_HEADER: [u8; 17] = [
    0xa0, 0x0a, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0xa1, 0x44, 0x03, 0x42,
    0x00,
];
/// P-256 group order N, little-endian 64-bit limbs.
const N: [u64; 5] = [
    0xf3b9_cac2_fc63_2551,
    0xbce6_faad_a717_9e84,
    0xffff_ffff_ffff_ffff,
    0xffff_ffff_0000_0000,
    0,
];

/// An ECDSA P-256 private key.
pub struct PrivateKey {
    scalar: [u8; 32],
}

fn sha512_halves(input: &[u8]) -> ([u8; 32], [u8; 32]) {
    let h = Sha512::digest(input);
    let mut next = [0; 32];
    let mut out = [0; 32];
    next.copy_from_slice(&h[..32]);
    out.copy_from_slice(&h[32..]);
    (next, out)
}

/// First `len` bytes of Go's `NewDetermRand(seed)` stream.
pub fn determ_rand(seed: &[u8], len: usize) -> Vec<u8> {
    let mut next = seed.to_vec();
    for _ in 0..DETERM_RAND_ITER {
        next = sha512_halves(&next).0.to_vec();
    }
    let mut buf = Vec::with_capacity(len + 32);
    while buf.len() < len {
        let (n, out) = sha512_halves(&next);
        buf.extend_from_slice(&out);
        next = n.to_vec();
    }
    buf.truncate(len);
    buf
}

/// `(big-endian bytes mod (N-1)) + 1`, as Go's `randFieldElement`.
fn field_element(bytes: &[u8]) -> [u8; 32] {
    let mut m = N;
    m[0] -= 1; // N-1: the low limb ends in ...51, no borrow
    let ge = |a: &[u64; 5], b: &[u64; 5]| (0..5).rev().map(|i| a[i].cmp(&b[i])).find(|o| o.is_ne());
    let mut r = [0u64; 5];
    for bit in bytes
        .iter()
        .flat_map(|b| (0..8).rev().map(move |i| (b >> i) & 1))
    {
        let mut carry = u64::from(bit);
        for limb in r.iter_mut() {
            let top = *limb >> 63;
            *limb = (*limb << 1) | carry;
            carry = top;
        }
        if ge(&r, &m) != Some(std::cmp::Ordering::Less) {
            let mut borrow = 0;
            for (limb, sub) in r.iter_mut().zip(m) {
                let (d1, b1) = limb.overflowing_sub(sub);
                let (d2, b2) = d1.overflowing_sub(borrow);
                *limb = d2;
                borrow = u64::from(b1 || b2);
            }
        }
    }
    // + 1 (cannot overflow: r < N-1)
    let mut carry = 1;
    for limb in r.iter_mut() {
        let (v, c) = limb.overflowing_add(carry);
        *limb = v;
        carry = u64::from(c);
    }
    let mut out = [0u8; 32];
    for (i, limb) in r.iter().take(4).enumerate() {
        out[24 - 8 * i..32 - 8 * i].copy_from_slice(&limb.to_be_bytes());
    }
    out
}

fn ssh_string(out: &mut Vec<u8>, s: &[u8]) {
    out.extend_from_slice(&(s.len() as u32).to_be_bytes());
    out.extend_from_slice(s);
}

impl PrivateKey {
    /// Deterministic key for a non-empty seed (Go `GenerateKeyGo119`): the first
    /// 40 bytes of the seeded stream, reduced into `[1, N-1]`.
    pub fn from_seed(seed: &[u8]) -> PrivateKey {
        PrivateKey {
            scalar: field_element(&determ_rand(seed, 40)),
        }
    }

    pub fn scalar_bytes(&self) -> [u8; 32] {
        self.scalar
    }

    /// Uncompressed SEC1 point.
    pub fn public_point(&self) -> [u8; 65] {
        let sk = p256::SecretKey::from_bytes(&self.scalar.into()).expect("scalar in range");
        let enc = sk.public_key().to_sec1_bytes();
        enc.as_ref().try_into().expect("uncompressed point")
    }

    /// SEC1 `ECPrivateKey` DER, byte-identical to Go's `x509.MarshalECPrivateKey`.
    fn sec1_der(&self) -> Vec<u8> {
        let mut der = DER_PREFIX.to_vec();
        der.extend_from_slice(&self.scalar);
        der.extend_from_slice(&DER_CURVE_AND_PUBLIC_HEADER);
        der.extend_from_slice(&self.public_point());
        der
    }

    /// `-----BEGIN EC PRIVATE KEY-----` PEM, trailing newline.
    pub fn pem(&self) -> String {
        let b64 = STANDARD.encode(self.sec1_der());
        let mut out = String::from("-----BEGIN EC PRIVATE KEY-----\n");
        for line in b64.as_bytes().chunks(64) {
            out.push_str(std::str::from_utf8(line).expect("base64 is ascii"));
            out.push('\n');
        }
        out.push_str("-----END EC PRIVATE KEY-----\n");
        out
    }

    /// `ck-` + unpadded base64 of the SEC1 DER.
    pub fn chisel_key(&self) -> String {
        format!(
            "{CHISEL_KEY_PREFIX}{}",
            STANDARD_NO_PAD.encode(self.sec1_der())
        )
    }

    fn ssh_blob(&self) -> Vec<u8> {
        let mut blob = Vec::new();
        ssh_string(&mut blob, SSH_KEY_TYPE.as_bytes());
        ssh_string(&mut blob, b"nistp256");
        ssh_string(&mut blob, &self.public_point());
        blob
    }

    /// ssh `authorized_keys` line, no newline.
    pub fn public_key(&self) -> String {
        format!("{SSH_KEY_TYPE} {}", STANDARD.encode(self.ssh_blob()))
    }

    /// Base64 SHA-256 of the ssh public key blob.
    pub fn fingerprint(&self) -> String {
        STANDARD.encode(Sha256::digest(self.ssh_blob()))
    }
}

/// Resolve the server host key like Go's `main.go` + `server.NewServer`:
/// `--keyfile` (or `CHISEL_KEY_FILE`) beats `--key` (or `CHISEL_KEY`); a keyfile
/// value starting with `ck-` is the key itself, otherwise a path. Errors carry
/// Go's messages.
pub fn server_key(
    _keyfile_flag: Option<&str>,
    _key_flag: Option<&str>,
    _env: &dyn Fn(&str) -> Option<String>,
) -> Result<PrivateKey, String> {
    todo!()
}

/// `chisel server --keygen <path|->`: write the `ck-` key for `seed` (random if
/// empty) to `path` with mode 0600, or to `stdout` (no newline) for `-`.
pub fn generate_key_file(
    _path: &str,
    _seed: &str,
    _stdout: &mut dyn std::io::Write,
) -> Result<(), String> {
    todo!()
}
