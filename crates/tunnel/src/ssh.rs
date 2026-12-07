//! SSH helpers shared by the chisel client and server: algorithm preferences and channel
//! rejections.

use std::borrow::Cow;

use russh::{ChannelOpenFailure, Preferred, cipher, compression};

/// Go's cipher preference (`x/crypto/ssh/common.go:116-123`, v0.59.0). AES-GCM comes first:
/// it is hardware-accelerated, where russh's own default leads with ChaCha20-Poly1305, which
/// is several times the CPU per byte. The negotiated cipher follows the *client's* order, so
/// both ends of a rust-rust tunnel must set it.
const CIPHERS: &[cipher::Name] = &[
    cipher::AES_128_GCM,
    cipher::AES_256_GCM,
    cipher::CHACHA20_POLY1305,
    cipher::AES_128_CTR,
    cipher::AES_192_CTR,
    cipher::AES_256_CTR,
];

/// russh's defaults with Go's cipher order, and no compression: Go's `x/crypto/ssh` offers
/// none, and a compressor before authentication hands an unauthenticated peer a decompressor.
pub fn preferred() -> Preferred {
    Preferred {
        cipher: Cow::Borrowed(CIPHERS),
        compression: Cow::Borrowed(&[compression::NONE]),
        ..Preferred::DEFAULT
    }
}

/// `ssh.Prohibited` with Go's reject message, as Go's tunnel rejects channels
/// (`tunnel_out_ssh.go:36-62`). russh's `AdministrativelyProhibited` would send its own
/// description, "Administratively prohibited", instead.
pub fn prohibited(reason: &str) -> ChannelOpenFailure {
    ChannelOpenFailure::Other {
        code: 1,
        reason: reason.into(),
    }
}

/// The negotiated lists, pinned (crs-wwxa.10; `docs/security/crypto.md`). Changing one is a
/// security decision: update the doc with the test.
#[cfg(test)]
mod tests {
    use super::*;

    fn names<T: AsRef<str>>(items: &[T]) -> Vec<&str> {
        items.iter().map(|n| n.as_ref()).collect()
    }

    #[test]
    fn key_exchange_is_pinned() {
        assert_eq!(
            names(&preferred().kex),
            [
                "mlkem768x25519-sha256",
                "curve25519-sha256",
                "curve25519-sha256@libssh.org",
                "diffie-hellman-group-exchange-sha256",
                "diffie-hellman-group18-sha512",
                "diffie-hellman-group17-sha512",
                "diffie-hellman-group16-sha512",
                "diffie-hellman-group15-sha512",
                "diffie-hellman-group14-sha256",
                // Not algorithms: ext-info (RFC 8308) and OpenSSH's strict kex, which closes
                // the Terrapin prefix-truncation attack.
                "ext-info-c",
                "ext-info-s",
                "kex-strict-c-v00@openssh.com",
                "kex-strict-s-v00@openssh.com",
            ]
        );
    }

    #[test]
    fn ciphers_and_macs_are_pinned() {
        let p = preferred();
        assert_eq!(
            names(&p.cipher),
            [
                "aes128-gcm@openssh.com",
                "aes256-gcm@openssh.com",
                "chacha20-poly1305@openssh.com",
                "aes128-ctr",
                "aes192-ctr",
                "aes256-ctr",
            ]
        );
        assert_eq!(
            names(&p.mac),
            [
                "hmac-sha2-512-etm@openssh.com",
                "hmac-sha2-256-etm@openssh.com",
                "hmac-sha2-512",
                "hmac-sha2-256",
            ]
        );
    }

    /// `ssh-rsa` (RSA with SHA-1) stays for host keys, for Go parity: see `docs/security/crypto.md`.
    #[test]
    fn host_key_types_are_pinned() {
        let got: Vec<String> = preferred().key.iter().map(|a| a.to_string()).collect();
        assert_eq!(
            got,
            [
                "ssh-ed25519",
                "ecdsa-sha2-nistp256",
                "ecdsa-sha2-nistp384",
                "ecdsa-sha2-nistp521",
                "rsa-sha2-512",
                "rsa-sha2-256",
                "ssh-rsa",
            ]
        );
    }

    /// Nothing legacy is offered anywhere: no SHA-1 key exchange or MAC, no CBC or 3DES.
    #[test]
    fn no_legacy_primitive_is_offered_for_transport() {
        let p = preferred();
        let all: Vec<&str> = [names(&p.kex), names(&p.cipher), names(&p.mac)].concat();
        for bad in ["sha1", "cbc", "3des", "arcfour", "group1-", "md5", "none"] {
            assert!(
                !all.iter().any(|n| n.contains(bad)),
                "{bad} is offered: {all:?}"
            );
        }
    }

    /// Go's `x/crypto/ssh` offers no compression, so none is needed for interop. Compression
    /// before authentication hands an unauthenticated peer a decompressor.
    #[test]
    fn compression_is_never_negotiated() {
        assert_eq!(names(&preferred().compression), ["none"]);
    }
}
