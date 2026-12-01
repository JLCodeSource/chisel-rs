//! The `config` request payload (port of `share/settings/config.go`).

use crate::json::null_as_default;
use crate::remote::Remote;

/// What a client sends right after the SSH handshake.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Config {
    #[serde(deserialize_with = "null_as_default")]
    pub version: String,
    /// Go marshals a nil slice as `null`; a `null` element is a zero `Remote`.
    #[serde(deserialize_with = "remotes_or_null")]
    pub remotes: Vec<Remote>,
}

fn remotes_or_null<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Remote>, D::Error> {
    let list: Vec<Option<Remote>> = null_as_default(d)?;
    Ok(list.into_iter().map(Option::unwrap_or_default).collect())
}

impl Config {
    /// Go's `DecodeConfig`.
    pub fn decode(bytes: &[u8]) -> Result<Config, String> {
        // Parse through `Value` first: its object map keeps the last of a duplicated key, as Go does
        // (serde's derive would reject it). A bare `null` is a no-op in Go.
        let invalid = |_| "Invalid JSON config".to_string();
        let value: serde_json::Value = serde_json::from_slice(bytes).map_err(invalid)?;
        if value.is_null() {
            return Ok(Config::default());
        }
        serde_json::from_value(value).map_err(invalid)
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
