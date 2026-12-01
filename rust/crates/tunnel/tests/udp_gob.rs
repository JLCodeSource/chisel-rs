//! `chisel_tunnel::udp` gob codec against fixtures/udp.json (golden bytes generated from Go's
//! `udpChannel`, `share/tunnel/udp.go`): the encoder must reproduce every frame byte for byte and
//! the async decoder must read every stream back.

use chisel_tunnel::udp::{Encoder, Packet, read_packet};
use serde_json::Value;

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn streams() -> Vec<Value> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../fixtures/udp.json");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(v["schema"], "chisel-rs/udp-frames/v1");
    v["streams"].as_array().unwrap().clone()
}

fn packets(stream: &Value) -> Vec<Packet> {
    stream["packets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| Packet {
            src: p["src"].as_str().unwrap().to_string(),
            payload: unhex(p["payload_hex"].as_str().unwrap()),
        })
        .collect()
}

#[test]
fn encoder_reproduces_every_golden_frame() {
    for s in streams() {
        let name = s["name"].as_str().unwrap();
        let mut enc = Encoder::new();
        for (i, (p, want)) in packets(&s)
            .iter()
            .zip(s["packets"].as_array().unwrap())
            .enumerate()
        {
            let got = enc.encode(&p.src, &p.payload);
            assert_eq!(
                got,
                unhex(want["frame_hex"].as_str().unwrap()),
                "{name}[{i}]"
            );
        }
    }
}

#[tokio::test]
async fn decoder_reads_every_golden_stream() {
    for s in streams() {
        let name = s["name"].as_str().unwrap();
        let bytes = unhex(s["stream_hex"].as_str().unwrap());
        let mut r = &bytes[..];
        let mut got = Vec::new();
        while let Some(p) = read_packet(&mut r)
            .await
            .unwrap_or_else(|e| panic!("{name}: {e}"))
        {
            got.push(p);
        }
        assert_eq!(got, packets(&s), "{name}");
    }
}

#[tokio::test]
async fn truncated_streams_are_errors_not_eof() {
    let s = &streams()[0];
    let bytes = unhex(s["stream_hex"].as_str().unwrap());
    for cut in [1, bytes.len() / 2, bytes.len() - 1] {
        let mut r = &bytes[..cut];
        let mut res = read_packet(&mut r).await;
        while let Ok(Some(_)) = res {
            res = read_packet(&mut r).await;
        }
        assert!(res.is_err(), "cut at {cut}");
    }
}

#[tokio::test]
async fn an_empty_stream_is_a_clean_end() {
    let mut r: &[u8] = &[];
    assert_eq!(read_packet(&mut r).await.unwrap(), None);
}
