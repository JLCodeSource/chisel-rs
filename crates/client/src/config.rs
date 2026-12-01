//! The `config` global request payload (docs/protocol.md §4.1).

use chisel_core::remote::Remote;
use serde::Serialize;

/// JSON for `settings.EncodeConfig`: compact, keys in Go struct order.
pub fn encode_config(version: &str, remotes: &[Remote]) -> String {
    let wire = WireConfig {
        version,
        remotes: (!remotes.is_empty()).then(|| remotes.iter().map(WireRemote::from).collect()),
    };
    serde_json::to_string(&wire).expect("config serialises")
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

    #[test]
    fn no_remotes_is_null_like_go() {
        assert_eq!(encode_config("v", &[]), r#"{"Version":"v","Remotes":null}"#);
    }
}
