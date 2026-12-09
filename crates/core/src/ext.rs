//! The shared types of the extension API (decision 0016 §2, §4), behind the `ext` feature.
//! Experimental: re-exported as `chisel_rs::ext`; use them from there.
//!
//! These are plain data: no registration, negotiation or traffic yet (later steps). The
//! constructors the core calls are `#[doc(hidden)]`, so embedders only read values.

use std::fmt;
use std::net::SocketAddr;

/// Bumped on every breaking change of the extension API (0016 §2). Independent of the
/// capability versions an extension negotiates on the wire.
pub const API_LEVEL: u32 = 1;

/// How a session authenticated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AuthMethod {
    /// A public key.
    Key,
    /// A password.
    Password,
}

/// Who authenticated: a snapshot, never a cached permission (0006 §8). Holds no key material.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Principal {
    identity: String,
    fingerprint: String,
    algorithm: String,
    auth: AuthMethod,
    has_remotes: bool,
    has_vpn: bool,
    has_mappings: bool,
}

impl Principal {
    #[doc(hidden)]
    pub fn new(
        identity: impl Into<String>,
        fingerprint: impl Into<String>,
        algorithm: impl Into<String>,
        auth: AuthMethod,
    ) -> Principal {
        Principal {
            identity: identity.into(),
            fingerprint: fingerprint.into(),
            algorithm: algorithm.into(),
            auth,
            has_remotes: false,
            has_vpn: false,
            has_mappings: false,
        }
    }

    #[doc(hidden)]
    #[must_use]
    pub fn with_grants(mut self, remotes: bool, vpn: bool, mappings: bool) -> Principal {
        (self.has_remotes, self.has_vpn, self.has_mappings) = (remotes, vpn, mappings);
        self
    }

    /// The identity's name.
    pub fn identity(&self) -> &str {
        &self.identity
    }

    /// The public key fingerprint, `SHA256:…`.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// The key algorithm, such as `ssh-ed25519`.
    pub fn algorithm(&self) -> &str {
        &self.algorithm
    }

    /// How the session authenticated.
    pub fn auth_method(&self) -> AuthMethod {
        self.auth
    }

    /// The identity may ask for port-forwarding remotes.
    pub fn has_remotes(&self) -> bool {
        self.has_remotes
    }

    /// The identity has a `vpn` grant.
    pub fn has_vpn(&self) -> bool {
        self.has_vpn
    }

    /// The identity has a `mappings` grant.
    pub fn has_mappings(&self) -> bool {
        self.has_mappings
    }
}

/// What the server saw of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SessionFacts {
    peer: Option<SocketAddr>,
    version: u32,
    post_quantum: bool,
    mtls_identity: Option<String>,
}

impl SessionFacts {
    #[doc(hidden)]
    pub fn new(peer: Option<SocketAddr>, version: u32) -> SessionFacts {
        SessionFacts {
            peer,
            version,
            post_quantum: false,
            mtls_identity: None,
        }
    }

    #[doc(hidden)]
    #[must_use]
    pub fn with_post_quantum(mut self, post_quantum: bool) -> SessionFacts {
        self.post_quantum = post_quantum;
        self
    }

    #[doc(hidden)]
    #[must_use]
    pub fn with_mtls_identity(mut self, identity: impl Into<String>) -> SessionFacts {
        self.mtls_identity = Some(identity.into());
        self
    }

    /// The peer address as the server sees it.
    pub fn peer_addr(&self) -> Option<SocketAddr> {
        self.peer
    }

    /// The version of the extension agreed for this session.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// The key exchange was the post-quantum hybrid.
    pub fn post_quantum(&self) -> bool {
        self.post_quantum
    }

    /// The identity string of a verified mTLS client certificate, if one was presented.
    pub fn mtls_identity(&self) -> Option<&str> {
        self.mtls_identity.as_deref()
    }
}

/// An extension's failure to start or to run.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The settings or registration are invalid.
    Config(String),
    /// The extension failed.
    Failed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Config(m) => write!(f, "invalid extension configuration: {m}"),
            Error::Failed(m) => write!(f, "extension failed: {m}"),
        }
    }
}

impl std::error::Error for Error {}

/// Why a request was refused: a stable code, as 0011's errors have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RefusalCode {
    Denied,
    Invalid,
    Limit,
    Unavailable,
    Internal,
}

/// The most bytes of a refusal's message that reach the peer.
const PEER_MESSAGE_MAX: usize = 200;

/// A refused request. The peer message goes to the peer; the detail only to the log. Neither
/// may quote a secret or another identity.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Refusal {
    code: RefusalCode,
    peer_message: String,
    detail: Option<String>,
}

impl Refusal {
    /// A refusal; the message is stripped of control characters and cut to 200 bytes.
    pub fn new(code: RefusalCode, peer_message: impl AsRef<str>) -> Refusal {
        let mut message = String::new();
        for c in peer_message.as_ref().chars().filter(|c| !c.is_control()) {
            if message.len() + c.len_utf8() > PEER_MESSAGE_MAX {
                break;
            }
            message.push(c);
        }
        Refusal {
            code,
            peer_message: message,
            detail: None,
        }
    }

    /// A detailed message for the log only.
    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Refusal {
        self.detail = Some(detail.into());
        self
    }

    pub fn code(&self) -> RefusalCode {
        self.code
    }

    /// The message the peer receives.
    pub fn peer_message(&self) -> &str {
        &self.peer_message
    }

    /// The message for the log only.
    pub fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.code, self.peer_message)
    }
}

impl std::error::Error for Refusal {}

/// The payload of a successful global request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reply {
    payload: Vec<u8>,
}

impl Reply {
    pub fn new(payload: Vec<u8>) -> Reply {
        Reply { payload }
    }

    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    pub fn into_payload(self) -> Vec<u8> {
        self.payload
    }
}
