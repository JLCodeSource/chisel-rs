//! The `config` request payload (port of `share/settings/config.go`).

use crate::extensions::Offer;
use crate::json::{null_as_default, to_go_json};
use crate::remote::Remote;
use serde::Serialize;

/// What a client sends right after the SSH handshake. [`Config::encode`] and [`Config::decode`]
/// are pinned byte for byte to Go by `fixtures/config.json`.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Deserialize)]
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
    /// Go's `EncodeConfig`: compact JSON, keys in Go struct order, `"Remotes":null` when there
    /// are none, escaped like `json.Marshal`.
    pub fn encode(&self) -> String {
        self.encode_with(None)
    }

    /// [`Config::encode`], plus the chisel-rs extension offer as one more key after Go's
    /// (decision 0005 §2). Without an offer the bytes are exactly Go's.
    pub fn encode_with(&self, offer: Option<&Offer>) -> String {
        to_go_json(&WireConfig {
            version: &self.version,
            remotes: (!self.remotes.is_empty()).then_some(self.remotes.as_slice()),
            extensions: offer,
        })
    }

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

/// Go's `settings.Config` as `json.Marshal` writes it: a nil slice is `null`. [`Remote`]
/// serializes with Go's field names, in Go's order.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct WireConfig<'a> {
    version: &'a str,
    remotes: Option<&'a [Remote]>,
    #[serde(rename = "ChiselRsExtensions", skip_serializing_if = "Option::is_none")]
    extensions: Option<&'a Offer>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::decode_remote;

    fn encode(version: &str, remotes: &[Remote]) -> String {
        Config {
            version: version.into(),
            remotes: remotes.to_vec(),
        }
        .encode()
    }

    #[test]
    fn matches_the_protocol_doc_example() {
        let r = decode_remote("3000").unwrap();
        assert_eq!(
            encode("1.2.3", &[r]),
            r#"{"Version":"1.2.3","Remotes":[{"LocalHost":"0.0.0.0","LocalPort":"3000","LocalProto":"tcp","RemoteHost":"127.0.0.1","RemotePort":"3000","RemoteProto":"tcp","Socks":false,"UDPSocks":false,"Reverse":false,"Stdio":false}]}"#
        );
    }

    #[test]
    fn reverse_and_several_remotes() {
        let rs = [
            decode_remote("R:8080:localhost:80").unwrap(),
            decode_remote("1.1.1.1:53/udp").unwrap_or_default(),
        ];
        let json: serde_json::Value = serde_json::from_str(&encode("v", &rs)).unwrap();
        assert_eq!(json["Remotes"][0]["Reverse"], true);
        assert_eq!(json["Remotes"][0]["RemoteHost"], "localhost");
        assert_eq!(json["Remotes"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn no_remotes_is_null_like_go() {
        assert_eq!(encode("v", &[]), r#"{"Version":"v","Remotes":null}"#);
    }

    /// Go marshals a nil remote slice as `null` and decodes it back to an empty one.
    #[test]
    fn null_remotes_decode_as_empty() {
        let cfg = Config::decode(br#"{"Version":"0","Remotes":null}"#).unwrap();
        assert!(cfg.remotes.is_empty());
    }
}
