//! The node admin API shared by both roles (decision 0015): the `admin` capability, the
//! identity grant and the wire shapes of the `admin@D` channel.

use crate::extensions::Capability;

/// The `admin` extension (0015 §4): it opens channels of its own, so it needs a domain.
pub const CAPABILITY: Capability = Capability {
    name: "admin",
    versions: &[1],
    wire_names: true,
};

/// The channel type's local name: `admin@<domain>` on the wire.
pub const CHANNEL: &str = "admin";

/// One frame is at most 1 MiB (0015 §4, the framing of 0011 §4).
pub const MAX_FRAME: usize = 1024 * 1024;

/// The `admin` field of an identity (0015 §2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminGrant {
    /// `reader`, `operator` or `owner`; `None` is no admin.
    pub role: Option<String>,
    pub scopes: Vec<String>,
    pub not_after: Option<jiff::Timestamp>,
    pub signers: Vec<String>,
    pub approvals: u32,
}
