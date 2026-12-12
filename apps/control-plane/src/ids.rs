//! Random ids and token hashes (decision 0023 §3: ids are 128 random bits, never sequential, so
//! one tenant cannot count another's objects).

use std::fmt;

use sha2::{Digest, Sha256};

/// `N` bytes from the operating system's random source.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).expect("the operating system's random source");
    bytes
}

/// Lower-case hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The bytes of lower-case or upper-case hex, or `None`.
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

/// The SHA-256 of `data`, in hex: how session tokens, set-up tokens and browser requests are
/// stored (0023 §5: "as SHA-256 hashes").
pub fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

/// A fresh 256-bit secret, in hex: session tokens and the set-up token (0023 §3, §4).
pub fn secret() -> String {
    hex(&random_bytes::<32>())
}

macro_rules! id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name([u8; 16]);

        impl $name {
            /// A fresh random id.
            pub fn random() -> Self {
                Self(random_bytes())
            }

            /// The id written as 32 hex digits, or `None`.
            pub fn parse(text: &str) -> Option<Self> {
                let bytes = unhex(text)?;
                Some(Self(bytes.try_into().ok()?))
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&hex(&self.0))
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({self})", stringify!($name))
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.collect_str(self)
            }
        }
    };
}

id!(
    /// A tenant: an organisation, the unit of isolation.
    TenantId
);
id!(
    /// An operator within a tenant.
    OperatorId
);
id!(
    /// A fleet within a tenant.
    FleetId
);
id!(
    /// A sign-in session.
    SessionId
);
id!(
    /// A certificate authority a tenant owner registered.
    CaId
);
