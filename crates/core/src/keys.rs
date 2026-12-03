//! Key derivation, bit-compatible with Go's `share/ccrypto`.

use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair};
use russh::keys::ssh_encoding::Encode;
use russh::keys::ssh_key::private::{EcdsaKeypair, KeypairData};
use sha2::{Digest, Sha256, Sha512};

const DETERM_RAND_ITER: usize = 2048;
const CHISEL_KEY_PREFIX: &str = "ck-";
const PASSPHRASE_PROTECTED: &str = "ssh: this private key is passphrase protected";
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

    /// Seeded key, or a random one when `seed` is empty (Go's `seed2PrivateKey`).
    pub fn from_optional_seed(seed: &str) -> PrivateKey {
        if seed.is_empty() {
            PrivateKey::random()
        } else {
            PrivateKey::from_seed(seed.as_bytes())
        }
    }

    /// Fresh random key (Go uses `crypto/rand` for an empty seed). Same distribution
    /// as the seeded path: 40 random bytes reduced into `[1, N-1]`.
    pub fn random() -> PrivateKey {
        let mut buf = [0u8; 40];
        getrandom::fill(&mut buf).expect("system randomness");
        PrivateKey {
            scalar: field_element(&buf),
        }
    }

    /// Parse a SEC1 `ECPrivateKey` DER (what Go's `x509.ParseECPrivateKey` accepts for P-256).
    pub fn from_sec1_der(der: &[u8]) -> Result<PrivateKey, String> {
        let sk = p256::SecretKey::from_sec1_der(der).map_err(|e| e.to_string())?;
        Ok(PrivateKey {
            scalar: sk.to_bytes().into(),
        })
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
        fingerprint_sha256(&self.ssh_blob())
    }
}

/// A server host key: any key `ssh.ParsePrivateKey` accepts, not only the P-256 keys chisel derives.
#[derive(Clone)]
pub struct HostKey {
    key: russh::keys::PrivateKey,
    /// For an ECDSA P-256 key, the ring key pair it signs with (assembly P-256, like Go's).
    /// Built once: setting it up checks the public point (a scalar multiplication), which
    /// ssh-key's own signing repeats for every signature. ring, not aws-lc-rs: aws-lc's ECDSA
    /// draws its nonce from its own DRBG, whose first use seeds from CPU jitter entropy, tens
    /// of milliseconds of CPU per process; ring takes the nonce from `getrandom`.
    p256: Option<Arc<EcdsaKeyPair>>,
}

impl HostKey {
    fn new(key: russh::keys::PrivateKey) -> HostKey {
        let p256 = match key.key_data() {
            KeypairData::Ecdsa(EcdsaKeypair::NistP256 { private, public }) => {
                EcdsaKeyPair::from_private_key_and_public_key(
                    &ECDSA_P256_SHA256_FIXED_SIGNING,
                    private.as_slice(),
                    public.as_bytes(),
                    &SystemRandom::new(),
                )
                .ok()
                .map(Arc::new)
            }
            _ => None,
        };
        HostKey { key, p256 }
    }

    /// The key in the form the SSH server takes.
    pub fn ssh_key(&self) -> &russh::keys::PrivateKey {
        &self.key
    }

    /// Signs `data` (the key exchange hash) as an `ecdsa-sha2-nistp256` SSH signature, with
    /// a random nonce like Go's `crypto/ecdsa`. `None` for other key types, which russh signs
    /// itself (an RSA signature depends on the negotiated hash, which this does not see).
    pub fn sign(&self, data: &[u8]) -> Option<Vec<u8>> {
        let pair = self.p256.as_ref()?;
        let fixed = pair.sign(&SystemRandom::new(), data).ok()?;
        let signature = p256::ecdsa::Signature::from_slice(fixed.as_ref()).ok()?;
        let signature = russh::keys::ssh_key::Signature::try_from(signature).ok()?;
        signature.encode_vec().ok()
    }

    /// The SSH server's [`russh::server::HostKeySigner`] for this key: it signs with
    /// [`HostKey::sign`] when russh asks for this key, and leaves any other key to russh.
    pub fn signer(&self) -> Arc<russh::server::HostKeySigner> {
        let host = self.clone();
        Arc::new(move |key: &russh::keys::PrivateKey, data: &[u8]| {
            if key.public_key() == host.key.public_key() {
                host.sign(data)
            } else {
                None
            }
        })
    }

    /// Base64 SHA-256 of the ssh public key blob (the `Fingerprint <fp>` log line).
    pub fn fingerprint(&self) -> String {
        let blob = self
            .key
            .public_key()
            .to_bytes()
            .expect("public key encodes");
        fingerprint_sha256(&blob)
    }
}

impl PrivateKey {
    /// This key as a [`HostKey`].
    pub fn host_key(&self) -> HostKey {
        let secret = p256::SecretKey::from_bytes(&self.scalar.into()).expect("scalar in range");
        let keypair = EcdsaKeypair::NistP256 {
            public: p256::elliptic_curve::sec1::ToSec1Point::to_sec1_point(
                &secret.public_key(),
                false,
            ),
            private: secret.into(),
        };
        HostKey::new(keypair.into())
    }
}

/// Base64 SHA-256 of an ssh public key blob (Go's `ccrypto.FingerprintKey`).
pub fn fingerprint_sha256(blob: &[u8]) -> String {
    STANDARD.encode(Sha256::digest(blob))
}

/// Deprecated MD5 fingerprint: all 16 octets as lowercase hex joined by `:`.
pub fn fingerprint_md5(blob: &[u8]) -> String {
    let digest = md5::compute(blob);
    let octets: Vec<String> = digest.0.iter().map(|b| format!("{b:02x}")).collect();
    octets.join(":")
}

/// What a successful [`verify_fingerprint`] saw.
#[derive(Debug, PartialEq, Eq)]
pub enum FingerprintMatch {
    /// No fingerprint was requested, so any key is accepted.
    Unchecked,
    /// The base64 SHA-256 form matched.
    Sha256,
    /// The deprecated MD5 form matched; callers should nudge users to this SHA-256 value.
    LegacyMd5 { sha256: String },
}

/// Go treats any non-empty `--fingerprint` that is not valid base64 as a legacy MD5 value.
fn is_legacy_md5(expect: &str) -> bool {
    !expect.is_empty() && STANDARD.decode(expect).is_err()
}

/// Go logs this before it verifies a legacy MD5 `--fingerprint`, so it appears even when the
/// check then fails. `None` unless `expect` is a non-empty, non-base64 (i.e. MD5) value.
pub fn legacy_md5_notice(expect: &str, blob: &[u8]) -> Option<String> {
    if !is_legacy_md5(expect) {
        return None;
    }
    let sha256 = fingerprint_sha256(blob);
    Some(format!(
        "Specified deprecated MD5 fingerprint ({expect}), please update to the new SHA256 fingerprint: {sha256}"
    ))
}

/// The client's host-key check (Go's `client.verifyServer`). `expect` is the `--fingerprint`
/// value: base64 SHA-256, or the full colon-separated MD5 form. Anything that is not valid
/// base64 is treated as MD5, and prefixes never match.
pub fn verify_fingerprint(expect: &str, blob: &[u8]) -> Result<FingerprintMatch, String> {
    if expect.is_empty() {
        return Ok(FingerprintMatch::Unchecked);
    }
    let sha256 = fingerprint_sha256(blob);
    if is_legacy_md5(expect) {
        let got = fingerprint_md5(blob);
        return if got == expect {
            Ok(FingerprintMatch::LegacyMd5 { sha256 })
        } else {
            Err(format!("Invalid fingerprint ({got})"))
        };
    }
    if sha256 == expect {
        Ok(FingerprintMatch::Sha256)
    } else {
        Err(format!("Invalid fingerprint ({sha256})"))
    }
}

fn decode_chisel_key(key: &str) -> Result<PrivateKey, String> {
    use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
    // Go's RawStdEncoding decoder skips \r and \n, rejects padding, ignores trailing bits.
    let engine = GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_padding_mode(DecodePaddingMode::RequireNone)
            .with_decode_allow_trailing_bits(true),
    );
    let raw: String = key[CHISEL_KEY_PREFIX.len()..]
        .chars()
        .filter(|c| !matches!(c, '\r' | '\n'))
        .collect();
    let der = engine.decode(raw).map_err(|e| e.to_string())?;
    PrivateKey::from_sec1_der(&der)
}

/// The first PEM block of a file, as Go's `pem.Decode` reads it (text before it is skipped).
struct PemBlock<'a> {
    typ: &'a str,
    /// Base64 body with RFC 1421 headers (`Proc-Type: ...`) dropped.
    body: String,
    /// A legacy `Proc-Type: 4,ENCRYPTED` header was present.
    encrypted: bool,
}

fn first_pem_block(pem: &str) -> Option<PemBlock<'_>> {
    const BEGIN: &str = "-----BEGIN ";
    let start = pem.find(BEGIN)? + BEGIN.len();
    let type_len = pem[start..].find("-----")?;
    let typ = &pem[start..start + type_len];
    let body_start = start + type_len + 5;
    let body_len = pem[body_start..].find(&format!("-----END {typ}-----"))?;
    let (mut body, mut encrypted) = (String::new(), false);
    for line in pem[body_start..body_start + body_len]
        .lines()
        .map(str::trim)
    {
        if line.contains(':') {
            encrypted |= line.starts_with("Proc-Type:") && line.contains("ENCRYPTED");
        } else {
            body.push_str(line);
        }
    }
    Some(PemBlock {
        typ,
        body,
        encrypted,
    })
}

/// `ssh.ParsePrivateKey` (`ParseRawPrivateKey`): the PEM types Go accepts, and its errors.
fn parse_pem(pem: &str) -> Result<HostKey, String> {
    let PemBlock {
        typ,
        body,
        encrypted,
    } = first_pem_block(pem).ok_or_else(|| "ssh: no key found".to_string())?;
    if typ == "ENCRYPTED PRIVATE KEY" || encrypted {
        return Err(PASSPHRASE_PROTECTED.to_string());
    }
    if !matches!(
        typ,
        "RSA PRIVATE KEY" | "PRIVATE KEY" | "EC PRIVATE KEY" | "OPENSSH PRIVATE KEY"
    ) {
        return Err(format!("ssh: unsupported key type {typ:?}"));
    }
    let block = format!("-----BEGIN {typ}-----\n{body}\n-----END {typ}-----\n");
    let key = russh::keys::decode_secret_key(&block, None).map_err(|e| match e {
        russh::keys::Error::KeyIsEncrypted => PASSPHRASE_PROTECTED.to_string(),
        e => e.to_string(),
    })?;
    Ok(HostKey::new(key))
}

fn is_chisel_key(s: &str) -> bool {
    s.starts_with(CHISEL_KEY_PREFIX)
}

/// Resolve the server host key like Go's `main.go` + `server.NewServer`:
/// `--keyfile` (or `CHISEL_KEY_FILE`) beats `--key` (or `CHISEL_KEY`); a keyfile
/// value starting with `ck-` is the key itself, otherwise a path. Errors carry
/// Go's messages.
pub fn server_key(
    keyfile_flag: Option<&str>,
    key_flag: Option<&str>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<HostKey, String> {
    let nonempty = |v: Option<String>| v.filter(|s| !s.is_empty());
    let keyfile =
        nonempty(keyfile_flag.map(String::from)).or_else(|| nonempty(env("CHISEL_KEY_FILE")));
    let seed = nonempty(key_flag.map(String::from)).or_else(|| nonempty(env("CHISEL_KEY")));
    let Some(keyfile) = keyfile else {
        return Ok(PrivateKey::from_optional_seed(&seed.unwrap_or_default()).host_key());
    };
    let content = if is_chisel_key(&keyfile) {
        keyfile
    } else {
        let bytes = std::fs::read(&keyfile)
            .map_err(|e| format!("Failed to read key file {keyfile}: {e}"))?;
        String::from_utf8_lossy(&bytes).into_owned()
    };
    if is_chisel_key(&content) {
        decode_chisel_key(&content)
            .map(|k| k.host_key())
            .map_err(|e| format!("Invalid chisel key: {e}"))
    } else {
        parse_pem(&content).map_err(|e| format!("Failed to parse key: {e}"))
    }
}

/// `chisel server --keygen <path|->`: write the `ck-` key for `seed` (random if
/// empty) to `path` with mode 0600, or to `stdout` (no newline) for `-`.
pub fn generate_key_file(
    path: &str,
    seed: &str,
    stdout: &mut dyn std::io::Write,
) -> Result<(), String> {
    let key = PrivateKey::from_optional_seed(seed).chisel_key();
    if path == "-" {
        return stdout.write_all(key.as_bytes()).map_err(|e| e.to_string());
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut file = opts.open(path).map_err(|e| e.to_string())?;
    std::io::Write::write_all(&mut file, key.as_bytes()).map_err(|e| e.to_string())
}
