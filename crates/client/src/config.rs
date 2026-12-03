//! The `config` global request payload (docs/protocol.md §4.1).

use chisel_core::remote::Remote;
use serde::Serialize;

/// JSON for `settings.EncodeConfig`: compact, keys in Go struct order, escaped like Go.
pub fn encode_config(version: &str, remotes: &[Remote]) -> String {
    let wire = WireConfig {
        version,
        remotes: (!remotes.is_empty()).then(|| remotes.iter().map(WireRemote::from).collect()),
    };
    let mut out = Vec::new();
    wire.serialize(&mut serde_json::Serializer::with_formatter(
        &mut out, GoEscapes,
    ))
    .expect("config serialises");
    String::from_utf8(out).expect("JSON is UTF-8")
}

/// serde_json's compact output plus the escapes Go's `json.Marshal` adds: `<`, `>` and `&`
/// (HTML-safe) and U+2028 / U+2029 (JavaScript-safe), as `\u` escapes. Quotes, backslashes and
/// control characters are already escaped as Go does, and DEL is left raw by both.
struct GoEscapes;

impl serde_json::ser::Formatter for GoEscapes {
    fn write_string_fragment<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        fragment: &str,
    ) -> std::io::Result<()> {
        let mut rest = 0;
        for (i, c) in fragment.char_indices() {
            if matches!(c, '<' | '>' | '&' | '\u{2028}' | '\u{2029}') {
                writer.write_all(&fragment.as_bytes()[rest..i])?;
                write!(writer, "\\u{:04x}", u32::from(c))?;
                rest = i + c.len_utf8();
            }
        }
        writer.write_all(&fragment.as_bytes()[rest..])
    }
}

#[derive(Serialize)]
struct WireConfig<'a> {
    #[serde(rename = "Version")]
    version: &'a str,
    #[serde(rename = "Remotes")]
    remotes: Option<Vec<WireRemote<'a>>>,
}

/// Go's `settings.Remote` has no json tags, so field names are the Go names.
#[derive(Serialize)]
struct WireRemote<'a> {
    #[serde(rename = "LocalHost")]
    local_host: &'a str,
    #[serde(rename = "LocalPort")]
    local_port: &'a str,
    #[serde(rename = "LocalProto")]
    local_proto: &'a str,
    #[serde(rename = "RemoteHost")]
    remote_host: &'a str,
    #[serde(rename = "RemotePort")]
    remote_port: &'a str,
    #[serde(rename = "RemoteProto")]
    remote_proto: &'a str,
    #[serde(rename = "Socks")]
    socks: bool,
    #[serde(rename = "UDPSocks")]
    udpsocks: bool,
    #[serde(rename = "Reverse")]
    reverse: bool,
    #[serde(rename = "Stdio")]
    stdio: bool,
}

impl<'a> From<&'a Remote> for WireRemote<'a> {
    fn from(r: &'a Remote) -> Self {
        Self {
            local_host: &r.local_host,
            local_port: &r.local_port,
            local_proto: &r.local_proto,
            remote_host: &r.remote_host,
            remote_port: &r.remote_port,
            remote_proto: &r.remote_proto,
            socks: r.socks,
            udpsocks: r.udpsocks,
            reverse: r.reverse,
            stdio: r.stdio,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chisel_core::remote::decode_remote;

    #[test]
    fn matches_the_protocol_doc_example() {
        let r = decode_remote("3000").unwrap();
        assert_eq!(
            encode_config("1.2.3", &[r]),
            r#"{"Version":"1.2.3","Remotes":[{"LocalHost":"0.0.0.0","LocalPort":"3000","LocalProto":"tcp","RemoteHost":"127.0.0.1","RemotePort":"3000","RemoteProto":"tcp","Socks":false,"UDPSocks":false,"Reverse":false,"Stdio":false}]}"#
        );
    }

    #[test]
    fn reverse_and_several_remotes() {
        let rs = [
            decode_remote("R:8080:localhost:80").unwrap(),
            decode_remote("1.1.1.1:53/udp").unwrap_or_default(),
        ];
        let json: serde_json::Value = serde_json::from_str(&encode_config("v", &rs)).unwrap();
        assert_eq!(json["Remotes"][0]["Reverse"], true);
        assert_eq!(json["Remotes"][0]["RemoteHost"], "localhost");
        assert_eq!(json["Remotes"].as_array().unwrap().len(), 2);
    }

    /// `fixtures/config.json`: the exact bytes Go's `EncodeConfig` sends (asserted against Go by
    /// `TestFixtureConfig`), and the server's decode reads them back to the same bytes.
    #[test]
    fn matches_go_byte_for_byte_and_round_trips() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/config.json");
        let fx: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(fx["schema"], "chisel-rs/config/v1");
        let cases = fx["cases"].as_array().unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let version = case["version"].as_str().unwrap();
            let want = case["json"].as_str().unwrap();
            let remotes: Vec<Remote> = case["remotes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| decode_remote(r.as_str().unwrap()).unwrap())
                .collect();
            assert_eq!(encode_config(version, &remotes), want, "{name}");
            let back = chisel_core::config::Config::decode(want.as_bytes()).unwrap();
            assert_eq!(
                encode_config(&back.version, &back.remotes),
                want,
                "{name}: round trip"
            );
        }
    }

    #[test]
    fn no_remotes_is_null_like_go() {
        assert_eq!(encode_config("v", &[]), r#"{"Version":"v","Remotes":null}"#);
    }
}
