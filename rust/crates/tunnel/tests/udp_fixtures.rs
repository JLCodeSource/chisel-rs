//! Reads fixtures/udp.json (generated from Go, `share/tunnel/udp.go`) and
//! checks that each gob stream decodes to the listed `{src, payload}` fields.
//! The decoder handles exactly the udpPacket framing; crs-ka4.1 lifts it into
//! the UDP forwarder.

use serde_json::Value;

#[derive(Debug, PartialEq)]
struct UdpPacket {
    src: String,
    payload: Vec<u8>,
}

/// Decode every gob message in `stream`, returning the udpPacket values.
fn decode_stream(_stream: &[u8]) -> Result<Vec<UdpPacket>, String> {
    Err("gob decoder not implemented".into())
}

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

fn want_packets(stream: &Value) -> Vec<UdpPacket> {
    stream["packets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| UdpPacket {
            src: p["src"].as_str().unwrap().to_string(),
            payload: unhex(p["payload_hex"].as_str().unwrap()),
        })
        .collect()
}

#[test]
fn every_stream_decodes_to_the_listed_fields() {
    let f = fixture();
    let streams = f["streams"].as_array().unwrap();
    assert!(streams.len() >= 9);
    for s in streams {
        let name = s["name"].as_str().unwrap();
        let got = decode_stream(&unhex(s["stream_hex"].as_str().unwrap()))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(got, want_packets(s), "{name}");
    }
}

#[test]
fn frames_concatenate_to_the_stream_and_only_the_first_has_the_type_definition() {
    let f = fixture();
    for s in f["streams"].as_array().unwrap() {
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
        // Frames decode one by one with no state beyond the first.
        let first = decode_stream(&frames[0]).unwrap();
        assert_eq!(first.len(), 1, "{name}");
        for (i, fr) in frames.iter().enumerate().skip(1) {
            let mut with_first = frames[0].clone();
            with_first.extend_from_slice(fr);
            let got = decode_stream(&with_first).unwrap();
            assert_eq!(got.len(), 2, "{name}[{i}]");
        }
    }
}

#[test]
fn truncated_streams_are_errors() {
    let f = fixture();
    let s = &f["streams"][0];
    let bytes = unhex(s["stream_hex"].as_str().unwrap());
    for cut in [1, bytes.len() / 2, bytes.len() - 1] {
        assert!(decode_stream(&bytes[..cut]).is_err(), "cut at {cut}");
    }
}
