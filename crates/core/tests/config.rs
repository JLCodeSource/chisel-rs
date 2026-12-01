//! `Config::decode` against what the Go client sends (`settings.EncodeConfig`).

use chisel_core::config::Config;
use chisel_core::remote::decode_remote;

/// Output of Go's `settings.EncodeConfig` (version `0.0.0-src`) for the remotes
/// `3000:google.com:80`, `R:0.0.0.0:2222:localhost:22` and `127.0.0.1:1080:socks`.
const GO_CONFIG: &str = r#"{"Version":"0.0.0-src","Remotes":[{"LocalHost":"0.0.0.0","LocalPort":"3000","LocalProto":"tcp","RemoteHost":"google.com","RemotePort":"80","RemoteProto":"tcp","Socks":false,"UDPSocks":false,"Reverse":false,"Stdio":false},{"LocalHost":"0.0.0.0","LocalPort":"2222","LocalProto":"tcp","RemoteHost":"localhost","RemotePort":"22","RemoteProto":"tcp","Socks":false,"UDPSocks":false,"Reverse":true,"Stdio":false},{"LocalHost":"127.0.0.1","LocalPort":"1080","LocalProto":"tcp","RemoteHost":"","RemotePort":"","RemoteProto":"tcp","Socks":true,"UDPSocks":false,"Reverse":false,"Stdio":false}]}"#;

#[test]
fn decodes_the_go_clients_config() {
    let cfg = Config::decode(GO_CONFIG.as_bytes()).unwrap();
    assert_eq!(cfg.version, "0.0.0-src");
    assert_eq!(cfg.remotes.len(), 3);
    assert_eq!(cfg.remotes[0], decode_remote("3000:google.com:80").unwrap());
    assert_eq!(
        cfg.remotes[1],
        decode_remote("R:0.0.0.0:2222:localhost:22").unwrap()
    );
    assert_eq!(
        cfg.remotes[2],
        decode_remote("127.0.0.1:1080:socks").unwrap()
    );
}

#[test]
fn missing_fields_default_like_go() {
    let cfg = Config::decode(br#"{"Remotes":[{"Reverse":true}]}"#).unwrap();
    assert_eq!(cfg.version, "");
    assert!(cfg.remotes[0].reverse);
    assert_eq!(cfg.remotes[0].local_host, "");
    assert_eq!(Config::decode(b"{}").unwrap(), Config::default());
}

#[test]
fn invalid_json_has_gos_message() {
    assert_eq!(
        Config::decode(b"not json"),
        Err("Invalid JSON config".into())
    );
    assert_eq!(Config::decode(b"[1]"), Err("Invalid JSON config".into()));
}

/// Go's encoding/json turns `null` into the zero value for strings, bools and structs.
#[test]
fn null_values_decode_as_zero_values_like_go() {
    let cfg = Config::decode(br#"{"Version":null,"Remotes":null}"#).unwrap();
    assert_eq!(cfg, Config::default());
    let cfg = Config::decode(
        br#"{"Remotes":[{"LocalHost":null,"LocalPort":"80","Socks":null,"Reverse":null},null]}"#,
    )
    .unwrap();
    assert_eq!(cfg.remotes.len(), 2);
    assert_eq!(cfg.remotes[0].local_host, "");
    assert_eq!(cfg.remotes[0].local_port, "80");
    assert!(!cfg.remotes[0].socks && !cfg.remotes[0].reverse);
    assert_eq!(cfg.remotes[1], Default::default());
    // A bare `null` is a no-op in Go.
    assert_eq!(Config::decode(b"null").unwrap(), Config::default());
}

/// Go keeps the last of a duplicated key; trailing garbage is an error in both.
#[test]
fn duplicate_keys_last_wins_and_trailing_garbage_fails() {
    let cfg = Config::decode(br#"{"Version":"a","Version":"b"}"#).unwrap();
    assert_eq!(cfg.version, "b");
    assert_eq!(
        Config::decode(br#"{"Version":"a"} x"#),
        Err("Invalid JSON config".into())
    );
}
