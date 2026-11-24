//! The `config` request payload (port of `share/settings/config.go`).

use serde::Deserialize;

use crate::remote::Remote;

/// What a client sends right after the SSH handshake.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Config {
    pub version: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub remotes: Vec<Remote>,
}

/// Go marshals a nil slice as `null` and decodes it back to an empty one.
fn null_as_empty<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Remote>, D::Error> {
    Ok(Option::<Vec<Remote>>::deserialize(d)?.unwrap_or_default())
}

impl Config {
    /// Go's `DecodeConfig`.
    pub fn decode(bytes: &[u8]) -> Result<Config, String> {
        serde_json::from_slice(bytes).map_err(|_| "Invalid JSON config".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Go marshals a nil remote slice as `null` and decodes it back to an empty one.
    #[test]
    fn null_remotes_decode_as_empty() {
        let cfg = Config::decode(br#"{"Version":"0","Remotes":null}"#).unwrap();
        assert!(cfg.remotes.is_empty());
    }
}
