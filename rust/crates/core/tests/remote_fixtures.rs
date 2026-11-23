//! Drives `chisel_core::remote` from `fixtures/remotes.json` (schema in `fixtures/README.md`).

use chisel_core::remote::{decode_remote, l4_proto};
use serde_json::Value;

fn fixture() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../fixtures/remotes.json"
    );
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(v["schema"], "chisel-rs/remotes/v1");
    v
}

#[test]
fn l4proto_cases() {
    let fx = fixture();
    let cases = fx["l4proto"].as_array().unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let input = c["input"].as_str().unwrap();
        let (head, proto) = l4_proto(input);
        assert_eq!(head, c["head"].as_str().unwrap(), "head of {input:?}");
        assert_eq!(proto, c["proto"].as_str().unwrap(), "proto of {input:?}");
    }
}

fn remote_cases() -> Vec<Value> {
    let cases = fixture()["remotes"].as_array().unwrap().clone();
    assert!(!cases.is_empty());
    cases
}

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key]
        .as_str()
        .unwrap_or_else(|| panic!("missing string {key} in {v}"))
}

fn b(v: &Value, key: &str) -> bool {
    v[key]
        .as_bool()
        .unwrap_or_else(|| panic!("missing bool {key} in {v}"))
}

/// Coarse feature groups, so the parser can grow one group at a time.
fn group(case: &Value) -> &'static str {
    let Some(p) = case.get("parsed") else {
        return if s(case, "error") == "Invalid host" {
            "error-host"
        } else {
            "error"
        };
    };
    if b(p, "socks") || b(p, "stdio") {
        "socks-stdio"
    } else if b(p, "reverse") || s(p, "remote_proto") == "udp" {
        "reverse-udp"
    } else {
        "forward-tcp"
    }
}

fn check_case(case: &Value) {
    let name = s(case, "name");
    let input = s(case, "input");
    let got = decode_remote(input);
    if let Some(want) = case.get("error") {
        let err = got.expect_err(&format!("{name}: {input:?} should fail"));
        assert_eq!(
            err.to_string(),
            want.as_str().unwrap(),
            "{name}: error for {input:?}"
        );
        return;
    }
    let r = got.unwrap_or_else(|e| panic!("{name}: {input:?} should parse, got error {e}"));
    let p = &case["parsed"];
    let at = format!("{name}: {input:?}");
    assert_eq!(r.local_host, s(p, "local_host"), "{at} local_host");
    assert_eq!(r.local_port, s(p, "local_port"), "{at} local_port");
    assert_eq!(r.local_proto, s(p, "local_proto"), "{at} local_proto");
    assert_eq!(r.remote_host, s(p, "remote_host"), "{at} remote_host");
    assert_eq!(r.remote_port, s(p, "remote_port"), "{at} remote_port");
    assert_eq!(r.remote_proto, s(p, "remote_proto"), "{at} remote_proto");
    assert_eq!(r.socks, b(p, "socks"), "{at} socks");
    assert_eq!(r.udpsocks, b(p, "udpsocks"), "{at} udpsocks");
    assert_eq!(r.reverse, b(p, "reverse"), "{at} reverse");
    assert_eq!(r.stdio, b(p, "stdio"), "{at} stdio");
    let d = &case["derived"];
    assert_eq!(r.encode(), s(d, "encode"), "{at} encode");
    assert_eq!(r.to_string(), s(d, "string"), "{at} string");
    assert_eq!(r.local(), s(d, "local"), "{at} local");
    assert_eq!(r.remote(), s(d, "remote"), "{at} remote");
    assert_eq!(r.user_addr(), s(d, "user_addr"), "{at} user_addr");
}

fn check_group(want: &str) {
    let cases: Vec<_> = remote_cases()
        .into_iter()
        .filter(|c| group(c) == want)
        .collect();
    assert!(!cases.is_empty(), "no cases in group {want}");
    for c in &cases {
        check_case(c);
    }
}

#[test]
fn forward_tcp_cases() {
    check_group("forward-tcp");
}

#[test]
fn reverse_and_udp_cases() {
    check_group("reverse-udp");
}

#[test]
fn socks_udpsocks_and_stdio_cases() {
    check_group("socks-stdio");
}

#[test]
fn structural_error_cases() {
    check_group("error");
}

#[test]
fn invalid_host_cases() {
    check_group("error-host");
}
