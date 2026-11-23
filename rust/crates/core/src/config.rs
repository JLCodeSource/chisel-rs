//! The `config` request payload (port of `share/settings/config.go`).

use crate::remote::Remote;

/// What a client sends right after the SSH handshake.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Config {
    pub version: String,
    pub remotes: Vec<Remote>,
}

impl Config {
    /// Go's `DecodeConfig`.
    pub fn decode(_bytes: &[u8]) -> Result<Config, String> {
        todo!("decode the config JSON")
    }
}
