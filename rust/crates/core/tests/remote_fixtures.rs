//! Drives `chisel_core::remote` from `fixtures/remotes.json` (schema in `fixtures/README.md`).

use chisel_core::remote::l4_proto;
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
