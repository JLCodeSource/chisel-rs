//! The signed config bundle (decision 0015 §5, §10): its format, SSHSIG signing and the checks
//! a node makes before it looks at the config. Pure functions of their arguments: a server node
//! and a client node use them alike (decision 0017).

use jiff::Timestamp;
use russh::keys::PrivateKey;
use serde_json::{Map, Value};

/// The only bundle format there is.
pub const FORMAT: u64 = 1;
/// The largest bundle document accepted (§4).
pub const MAX_BYTES: usize = 1 << 20;
/// The most signatures on one bundle: bounds the work an unauthenticated document can ask for.
pub const MAX_SIGNATURES: usize = 16;

/// The SSHSIG namespace of bundle signatures under the extension `domain` (§5).
pub fn namespace(_domain: &str) -> String {
    String::new()
}

/// Why a bundle was refused; [`Error::code`] is the stable code of §4.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// Malformed, for another node or fleet, or carrying a signature that does not verify.
    Invalid(String),
    /// Signed by a key the grant does not list.
    Denied(String),
    /// Fewer distinct signers than the node asks for.
    NeedApprovals { need: u32, have: u32 },
    /// Expired, or its `seq` is not newer than the applied one.
    Stale(String),
    /// Built on a different base than the node has applied.
    Conflict(String),
    /// Too large, or too many signatures.
    Limit(String),
}

impl Error {
    pub fn code(&self) -> &'static str {
        ""
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Error {}

/// One entry of `signatures`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    /// The signer's `SHA256:…` fingerprint.
    pub key: String,
    /// The armoured SSHSIG, as `ssh-keygen -Y sign` writes it.
    pub sig: String,
}

/// Everything the signatures cover.
#[derive(Debug, Clone, PartialEq)]
pub struct Body {
    pub fleet: String,
    /// A node id, `"fleet"` (with `overrides`) or `"*"` (a template, which no node accepts).
    pub target: String,
    pub seq: u64,
    /// The [`Bundle::hash`] of the bundle this one replaces; `None` for a node's first.
    pub prev: Option<String>,
    pub issued: Timestamp,
    pub not_after: Timestamp,
    pub config: Map<String, Value>,
    /// Per-node patches of `config`, by node id (§5).
    pub overrides: Option<Map<String, Value>>,
}

/// The bundle a node last applied.
#[derive(Debug, Clone, Copy)]
pub struct Applied<'a> {
    pub seq: u64,
    pub hash: &'a str,
}

/// What a node holds a bundle against.
#[derive(Debug, Clone, Copy)]
pub struct Expect<'a> {
    /// The node's own id, its host-key fingerprint.
    pub node: &'a str,
    /// The fleet the node belongs to, if it knows one.
    pub fleet: Option<&'a str>,
    /// The extension domain.
    pub domain: &'a str,
    /// The fingerprints the admin's grant lists as `signers`.
    pub signers: &'a [String],
    /// Distinct signers needed: the higher of the grant's and the node limits'; at least 1.
    pub approvals: u32,
    pub applied: Option<Applied<'a>>,
    pub now: Timestamp,
}

/// What [`Bundle::verify`] established.
#[derive(Debug)]
#[non_exhaustive]
pub struct Verified<'a> {
    /// The distinct signers, sorted.
    pub signers: Vec<String>,
    /// The bundle's [`Bundle::hash`]: the next bundle's `prev`.
    pub hash: String,
    /// This node's entry of `overrides`, which the applier must merge into `config`.
    pub node_override: Option<&'a Value>,
}

/// A bundle: the signed body and its signatures.
#[derive(Debug, Clone, PartialEq)]
pub struct Bundle {
    pub body: Body,
    pub signatures: Vec<Signature>,
}

impl Bundle {
    /// An unsigned bundle of `body`.
    pub fn new(body: Body) -> Bundle {
        Bundle {
            body,
            signatures: Vec::new(),
        }
    }

    /// Read a bundle document; checks its shape, not its signatures.
    pub fn parse(_document: &[u8]) -> Result<Bundle, Error> {
        Err(Error::Invalid("not implemented".into()))
    }

    /// The canonical bytes every signature covers: the document without `signatures`.
    pub fn signed_bytes(&self) -> Result<Vec<u8>, Error> {
        Err(Error::Invalid("not implemented".into()))
    }

    /// `sha256:<hex>` of [`Bundle::signed_bytes`], so co-signing does not change it.
    pub fn hash(&self) -> Result<String, Error> {
        Err(Error::Invalid("not implemented".into()))
    }

    /// The whole document, in canonical form.
    pub fn to_json(&self) -> Result<Vec<u8>, Error> {
        Err(Error::Invalid("not implemented".into()))
    }

    /// Add `key`'s signature.
    pub fn sign(&mut self, _key: &PrivateKey, _domain: &str) -> Result<(), Error> {
        Err(Error::Invalid("not implemented".into()))
    }

    /// Add a signature made elsewhere over [`Bundle::signed_bytes`] (`ssh-keygen -Y sign`, an
    /// agent, a hardware token).
    pub fn add_signature(&mut self, _armored: &str) -> Result<(), Error> {
        Err(Error::Invalid("not implemented".into()))
    }

    /// Check the signatures, signer count, target, fleet, expiry, `seq` and `prev`, in that
    /// order: nothing the document says is acted on before its signatures hold.
    pub fn verify<'a>(&'a self, _expect: &Expect<'_>) -> Result<Verified<'a>, Error> {
        Err(Error::Invalid("not implemented".into()))
    }
}
