//! The node admin API (decision 0015), served on the `admin@D` channel of a session.

use std::sync::Arc;

use crate::identities::Identities;
#[cfg(test)]
use chisel_core::admin::MAX_FRAME;

/// What `--admin` and its settings give the hub.
pub(crate) struct Settings {
    /// The stable node id: the host key's `SHA256:` fingerprint.
    pub node: String,
    /// `--admin-name`, a label only.
    pub name: String,
    /// `--admin-audit`: the audit file.
    pub audit: String,
}

/// The server-wide admin state.
pub(crate) struct Hub;

impl Hub {
    pub(crate) fn new(_: Settings, _: Arc<Identities>) -> Result<Hub, String> {
        Ok(Hub)
    }
}

#[cfg(test)]
mod tests;
