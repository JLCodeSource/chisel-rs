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

/// The key exchange of `--require-pq` (crs-nuc5): the hybrid ML-KEM exchange alone. A peer
/// that cannot do it fails the handshake instead of falling back to a classical exchange.
/// ext-info (RFC 8308) and OpenSSH's strict kex are not algorithms and stay, so the Terrapin
/// protection does not depend on which exchange runs.
const KEX_PQ: &[russh::kex::Name] = &[
    russh::kex::MLKEM768X25519_SHA256,
    russh::kex::EXTENSION_SUPPORT_AS_CLIENT,
    russh::kex::EXTENSION_SUPPORT_AS_SERVER,
    russh::kex::EXTENSION_OPENSSH_STRICT_KEX_AS_CLIENT,
    russh::kex::EXTENSION_OPENSSH_STRICT_KEX_AS_SERVER,
];

/// [`preferred`] with only the hybrid post-quantum key exchange.
pub fn preferred_pq() -> Preferred {
    Preferred {
        kex: Cow::Borrowed(KEX_PQ),
        ..preferred()
    }
}

/// [`preferred_pq`] when `require_pq`, else [`preferred`].
pub fn preferred_for(require_pq: bool) -> Preferred {
    if require_pq {
        preferred_pq()
    } else {
        preferred()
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

    /// `--require-pq` (crs-nuc5): the hybrid ML-KEM exchange and nothing else, so a peer
    /// without it fails the handshake instead of falling back. ext-info and strict kex stay:
    /// they are not algorithms and closing Terrapin does not depend on the exchange.
    #[test]
    fn require_pq_key_exchange_is_pinned() {
        let pq = preferred_pq();
        assert_eq!(
            names(&pq.kex),
            [
                "mlkem768x25519-sha256",
                "ext-info-c",
                "ext-info-s",
                "kex-strict-c-v00@openssh.com",
                "kex-strict-s-v00@openssh.com",
            ]
        );
        let all = preferred();
        assert_eq!(names(&pq.cipher), names(&all.cipher));
        assert_eq!(names(&pq.mac), names(&all.mac));
        assert_eq!(names(&pq.compression), names(&all.compression));
        assert_eq!(
            pq.key.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
            all.key.iter().map(|a| a.to_string()).collect::<Vec<_>>()
        );
        assert_eq!(names(&preferred_for(true).kex), names(&pq.kex));
        assert_eq!(names(&preferred_for(false).kex), names(&all.kex));
    }

    struct Peer(std::sync::Arc<std::sync::Mutex<Option<String>>>);

    impl russh::client::Handler for Peer {
        type Error = russh::Error;
        async fn check_server_key(
            &mut self,
            _: &russh::keys::PublicKeyOrCertificate,
        ) -> Result<bool, Self::Error> {
            Ok(true)
        }
        async fn kex_done(
            &mut self,
            _: Option<&[u8]>,
            names: &russh::Names,
            _: &mut russh::client::Session,
        ) -> Result<(), Self::Error> {
            *self.0.lock().unwrap() = Some(names.kex.as_ref().to_owned());
            Ok(())
        }
    }

    struct Host;

    impl russh::server::Handler for Host {
        type Error = russh::Error;
    }

    /// One key exchange between a server offering `server` and a client offering `client`:
    /// the algorithm they agreed, or the client's error.
    async fn handshake(server: Preferred, client: Preferred) -> Result<String, russh::Error> {
        let key = chisel_core::keys::PrivateKey::from_seed(b"ssh-pq-test").host_key();
        let config = std::sync::Arc::new(russh::server::Config {
            keys: vec![key.ssh_key().clone()],
            preferred: server,
            ..Default::default()
        });
        let (server_io, client_io) = tokio::io::duplex(64 * 1024);
        tokio::spawn(async move {
            if let Ok(session) = russh::server::run_stream(config, server_io, Host).await {
                let _ = session.await;
            }
        });
        let agreed = std::sync::Arc::new(std::sync::Mutex::new(None));
        let config = std::sync::Arc::new(russh::client::Config {
            preferred: client,
            ..Default::default()
        });
        let _session =
            russh::client::connect_stream(config, client_io, Peer(agreed.clone())).await?;
        let got = agreed.lock().unwrap().clone();
        Ok(got.expect("kex_done ran"))
    }

    fn classical() -> Preferred {
        Preferred {
            kex: Cow::Borrowed(&[
                russh::kex::CURVE25519,
                russh::kex::EXTENSION_SUPPORT_AS_CLIENT,
                russh::kex::EXTENSION_SUPPORT_AS_SERVER,
                russh::kex::EXTENSION_OPENSSH_STRICT_KEX_AS_CLIENT,
                russh::kex::EXTENSION_OPENSSH_STRICT_KEX_AS_SERVER,
            ]),
            ..preferred()
        }
    }

    /// Both defaults and both PQ-only agree on the hybrid; a PQ-only side facing a peer that
    /// offers no ML-KEM fails the handshake, whichever side asked for it.
    #[tokio::test]
    async fn require_pq_refuses_a_peer_without_mlkem() {
        let hybrid = "mlkem768x25519-sha256";
        assert_eq!(handshake(preferred(), preferred()).await.unwrap(), hybrid);
        assert_eq!(
            handshake(preferred_pq(), preferred_pq()).await.unwrap(),
            hybrid
        );
        assert_eq!(
            handshake(preferred(), preferred_pq()).await.unwrap(),
            hybrid
        );
        assert_eq!(
            handshake(preferred_pq(), preferred()).await.unwrap(),
            hybrid
        );
        // Without PQ, a classical pair still works: that is the fallback `--require-pq` ends.
        assert_eq!(
            handshake(classical(), classical()).await.unwrap(),
            "curve25519-sha256"
        );
        assert!(handshake(classical(), preferred_pq()).await.is_err());
        assert!(handshake(preferred_pq(), classical()).await.is_err());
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
