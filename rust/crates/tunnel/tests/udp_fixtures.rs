//! Frame-level checks on fixtures/udp.json (generated from Go, `share/tunnel/udp.go`): the frames
//! concatenate to the stream, only the first carries the type definition, and each later frame is
//! a bare value. Byte-for-byte encode/decode lives in `udp_gob.rs`.

use chisel_tunnel::udp::read_packet;
use serde_json::Value;

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn fixture() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../fixtures/udp.json");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(v["schema"], "chisel-rs/udp-frames/v1");
    v
}

#[tokio::test]
async fn frames_concatenate_to_the_stream_and_only_the_first_has_the_type_definition() {
    let f = fixture();
    let streams = f["streams"].as_array().unwrap();
    assert!(streams.len() >= 9);
    for s in streams {
        let name = s["name"].as_str().unwrap();
        let frames: Vec<Vec<u8>> = s["packets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| unhex(p["frame_hex"].as_str().unwrap()))
            .collect();
        assert_eq!(
            frames.concat(),
            unhex(s["stream_hex"].as_str().unwrap()),
            "{name}"
        );
        for (i, fr) in frames.iter().enumerate() {
            // A bare value decodes to one packet; the first frame's definition is skipped.
            let mut r = &fr[..];
            assert!(read_packet(&mut r).await.unwrap().is_some(), "{name}[{i}]");
            assert_eq!(read_packet(&mut r).await.unwrap(), None, "{name}[{i}]");
            assert_eq!(fr.starts_with(&[0x2a, 0x7f]), i == 0, "{name}[{i}]");
        }
    }
}
