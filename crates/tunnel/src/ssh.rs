//! SSH helpers shared by the chisel client and server: algorithm preferences and channel
//! rejections.

use std::borrow::Cow;

use russh::{ChannelOpenFailure, Preferred, cipher};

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

/// russh's defaults with Go's cipher order.
pub fn preferred() -> Preferred {
    Preferred {
        cipher: Cow::Borrowed(CIPHERS),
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
