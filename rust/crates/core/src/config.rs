//! The `config` request payload (port of `share/settings/config.go`).

use crate::remote::Remote;

/// What a client sends right after the SSH handshake.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Config {
    pub version: String,
    pub remotes: Vec<Remote>,
}

impl Config {
    /// Go's `DecodeConfig`.
    pub fn decode(bytes: &[u8]) -> Result<Config, String> {
        serde_json::from_slice(bytes).map_err(|_| "Invalid JSON config".to_string())
    }
}
