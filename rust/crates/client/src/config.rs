//! The `config` global request payload (docs/protocol.md §4.1).

use chisel_core::remote::Remote;

/// JSON for `settings.EncodeConfig`: compact, keys in Go struct order.
pub fn encode_config(_version: &str, _remotes: &[Remote]) -> String {
    unimplemented!("encode_config")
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
