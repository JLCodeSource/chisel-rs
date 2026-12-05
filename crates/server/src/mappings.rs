//! Dynamic port mappings, server side (decision 0011 §2, §4, §5, §7): the server-wide
//! [`Hub`] and the per-session mapping table.

// Read by the mapping requests, which follow.
#![allow(dead_code)]

use chisel_core::mappings::MappingPolicy;

use crate::audit::AuditFile;

/// The server's mapping settings (`--mappings-*`).
#[derive(Debug)]
pub struct Settings {
    /// `--mappings-max`: dynamic mappings across all sessions.
    pub max: usize,
    /// `--mappings-allow-privileged`: rules' port ranges include ports below 1024.
    pub allow_privileged: bool,
    /// `--mappings-audit`.
    pub audit: Option<AuditFile>,
}

/// `--mappings-max`'s default (§7).
pub const DEFAULT_MAX: usize = 1024;

/// What every session's mappings share: the settings, and the counts and rates that span
/// sessions. `None` in the server's options when mappings are off.
#[derive(Debug)]
pub struct Hub {
    settings: Settings,
}

impl Hub {
    pub fn new(settings: Settings) -> Hub {
        Hub { settings }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }
}

/// The identity's mapping permission, read live from the identities index (0006 §8).
pub fn policy(ids: &crate::identities::Identities, name: &str) -> Option<MappingPolicy> {
    ids.get(name).and_then(|i| i.mappings)
}

#[cfg(test)]
mod tests;
