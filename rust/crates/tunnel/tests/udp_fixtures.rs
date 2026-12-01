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

/// Cursor over gob-encoded bytes (encoding/gob wire format).
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.0.len() < n {
            return Err("truncated gob stream".into());
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    /// gob unsigned int: one byte below 128, else a negated byte count then
    /// that many big-endian bytes.
    fn uint(&mut self) -> Result<u64, String> {
        let b = self.take(1)?[0];
        if b < 0x80 {
            return Ok(b as u64);
        }
        let n = (b as i8).wrapping_neg() as usize;
        if !(1..=8).contains(&n) {
            return Err(format!("bad uint length byte {b:#x}"));
        }
        Ok(self.take(n)?.iter().fold(0u64, |a, &x| (a << 8) | x as u64))
    }

    /// gob signed int: the low bit of the unsigned form is the sign.
    fn int(&mut self) -> Result<i64, String> {
        let u = self.uint()?;
        Ok(if u & 1 == 1 {
            !((u >> 1) as i64)
        } else {
            (u >> 1) as i64
        })
    }

    fn bytes(&mut self) -> Result<Vec<u8>, String> {
        let n = self.uint()? as usize;
        Ok(self.take(n)?.to_vec())
    }
}

/// Decode a udpPacket struct body: delta-coded fields (1 = Src, 2 = Payload),
/// zero-valued fields omitted, terminated by a 0 delta.
fn decode_packet(r: &mut Reader) -> Result<UdpPacket, String> {
    let mut p = UdpPacket {
        src: String::new(),
        payload: Vec::new(),
    };
    let mut field = 0;
    loop {
        let delta = r.uint()?;
        if delta == 0 {
            return Ok(p);
        }
        field += delta;
        match field {
            1 => p.src = String::from_utf8(r.bytes()?).map_err(|e| e.to_string())?,
            2 => p.payload = r.bytes()?,
            n => return Err(format!("unexpected field {n}")),
        }
    }
}

/// Decode every gob message in `stream`, returning the udpPacket values.
/// A negative type id is a type definition (sent once, first); it is skipped.
fn decode_stream(stream: &[u8]) -> Result<Vec<UdpPacket>, String> {
    let mut r = Reader(stream);
    let mut packets = Vec::new();
    while !r.0.is_empty() {
        let len = r.uint()? as usize;
        let mut msg = Reader(r.take(len)?);
        if msg.int()? < 0 {
            continue;
        }
        packets.push(decode_packet(&mut msg)?);
        if !msg.0.is_empty() {
            return Err("trailing bytes in message".into());
        }
    }
    Ok(packets)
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

fn stream_bytes(stream: &Value) -> Vec<u8> {
    unhex(stream["stream_hex"].as_str().unwrap())
}

fn frame_bytes(stream: &Value) -> Vec<Vec<u8>> {
    stream["packets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| unhex(p["frame_hex"].as_str().unwrap()))
        .collect()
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
        let got = decode_stream(&stream_bytes(s)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(got, want_packets(s), "{name}");
    }
}

#[test]
fn frames_concatenate_to_the_stream_and_only_the_first_has_the_type_definition() {
    let f = fixture();
    for s in f["streams"].as_array().unwrap() {
        let name = s["name"].as_str().unwrap();
        let frames = frame_bytes(s);
        assert_eq!(frames.concat(), stream_bytes(s), "{name}");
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
    let bytes = stream_bytes(s);
    for cut in [1, bytes.len() / 2, bytes.len() - 1] {
        assert!(decode_stream(&bytes[..cut]).is_err(), "cut at {cut}");
    }
}
