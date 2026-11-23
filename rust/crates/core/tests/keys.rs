//! Drives `chisel_core::keys` from fixtures/keys.json (generated from Go).

use chisel_core::keys::{PrivateKey, determ_rand};
use serde_json::Value;

fn fixture() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../fixtures/keys.json");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(v["schema"], "chisel-rs/keys/v1");
    v
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

#[test]
fn every_vector_matches_go_byte_for_byte() {
    let f = fixture();
    let vectors = f["vectors"].as_array().unwrap();
    assert!(vectors.len() >= 12);
    for v in vectors {
        let name = v["name"].as_str().unwrap();
        let seed = unhex(v["seed_hex"].as_str().unwrap());
        let want_rand = v["determ_rand_hex"].as_str().unwrap();
        assert_eq!(
            hex(&determ_rand(&seed, want_rand.len() / 2)),
            want_rand,
            "{name}: determ_rand"
        );
        let k = PrivateKey::from_seed(&seed);
        let s = |key: &str| v[key].as_str().unwrap().to_string();
        assert_eq!(
            hex(&k.scalar_bytes()),
            s("private_scalar_hex"),
            "{name}: scalar"
        );
        assert_eq!(
            hex(&k.public_point()),
            s("public_point_hex"),
            "{name}: point"
        );
        assert_eq!(k.pem(), s("pem"), "{name}: pem");
        assert_eq!(k.chisel_key(), s("chisel_key"), "{name}: chisel_key");
        assert_eq!(k.public_key(), s("public_key"), "{name}: public_key");
        assert_eq!(k.fingerprint(), s("fingerprint"), "{name}: fingerprint");
    }
}
