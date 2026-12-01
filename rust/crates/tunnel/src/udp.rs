//! UDP forwarding over a `chisel` SSH channel: a Go `encoding/gob` stream of
//! `udpPacket{Src string, Payload []byte}` values (Go `share/tunnel/udp.go:9-33`).
//!
//! Only this one struct type is ever sent, so the codec is hand-rolled rather than a general gob
//! implementation. Golden bytes live in `fixtures/udp.json`.

use std::io;

use tokio::io::{AsyncRead, AsyncReadExt};

/// One datagram and the source address it belongs to (`host:port`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Packet {
    pub src: String,
    pub payload: Vec<u8>,
}

/// gob type id Go assigns the first user type on a stream.
const TYPE_ID: u8 = 64;

/// The type-definition message gob sends once, before the first value of a stream
/// (wireType for `udpPacket` with fields `Src string`, `Payload []byte`).
const TYPE_DEFINITION: [u8; 43] = [
    0x2a, 0x7f, 0x03, 0x01, 0x01, 0x09, 0x75, 0x64, 0x70, 0x50, 0x61, 0x63, 0x6b, 0x65, 0x74, 0x01,
    0xff, 0x80, 0x00, 0x01, 0x02, 0x01, 0x03, 0x53, 0x72, 0x63, 0x01, 0x0c, 0x00, 0x01, 0x07, 0x50,
    0x61, 0x79, 0x6c, 0x6f, 0x61, 0x64, 0x01, 0x0a, 0x00, 0x00, 0x00,
];

/// Largest message Go's decoder accepts (`tooBig`, 1 GiB).
const MAX_MESSAGE: u64 = 1 << 30;

/// gob unsigned int: one byte below 128, else a negated byte count then big-endian bytes.
fn put_uint(out: &mut Vec<u8>, v: u64) {
    if v < 0x80 {
        out.push(v as u8);
        return;
    }
    let bytes = v.to_be_bytes();
    let skip = bytes.iter().take_while(|&&b| b == 0).count();
    out.push((8 - skip as u8).wrapping_neg());
    out.extend_from_slice(&bytes[skip..]);
}

fn put_bytes(out: &mut Vec<u8>, b: &[u8]) {
    put_uint(out, b.len() as u64);
    out.extend_from_slice(b);
}

/// Encodes packets for one stream; the first frame carries the type definition.
#[derive(Debug, Default)]
pub struct Encoder {
    sent_type: bool,
}

impl Encoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// The bytes Go's `gob.Encoder.Encode(udpPacket{src, payload})` writes: zero fields omitted.
    pub fn encode(&mut self, src: &str, payload: &[u8]) -> Vec<u8> {
        // type id 64 as a gob int is 128, i.e. uint 0xff 0x80.
        let mut body = vec![0xff, TYPE_ID * 2];
        let mut field = 0;
        let mut put_field = |body: &mut Vec<u8>, index: u64, value: &[u8]| {
            if !value.is_empty() {
                put_uint(body, index - field);
                field = index;
                put_bytes(body, value);
            }
        };
        put_field(&mut body, 1, src.as_bytes());
        put_field(&mut body, 2, payload);
        body.push(0);
        let mut out = Vec::with_capacity(TYPE_DEFINITION.len() + body.len() + 9);
        if !self.sent_type {
            out.extend_from_slice(&TYPE_DEFINITION);
            self.sent_type = true;
        }
        put_uint(&mut out, body.len() as u64);
        out.extend_from_slice(&body);
        out
    }
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// Cursor over one gob message body.
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        if self.0.len() < n {
            return Err(invalid("truncated gob message"));
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn uint(&mut self) -> io::Result<u64> {
        let b = self.take(1)?[0];
        if b < 0x80 {
            return Ok(u64::from(b));
        }
        let n = usize::from(b.wrapping_neg());
        if !(1..=8).contains(&n) {
            return Err(invalid(format!("bad gob uint length byte {b:#x}")));
        }
        Ok(self
            .take(n)?
            .iter()
            .fold(0, |a, &x| (a << 8) | u64::from(x)))
    }

    fn int(&mut self) -> io::Result<i64> {
        let u = self.uint()?;
        Ok(if u & 1 == 1 {
            !((u >> 1) as i64)
        } else {
            (u >> 1) as i64
        })
    }

    fn bytes(&mut self) -> io::Result<&'a [u8]> {
        let n = self.uint()?;
        self.take(usize::try_from(n).map_err(|_| invalid("gob length overflow"))?)
    }
}

/// Decode a value message body (after its type id): delta-coded fields 1 = Src, 2 = Payload.
fn decode_value(mut c: Cursor) -> io::Result<Packet> {
    let mut p = Packet::default();
    let mut field = 0;
    loop {
        let delta = c.uint()?;
        if delta == 0 {
            return Ok(p);
        }
        field += delta;
        match field {
            1 => {
                p.src = String::from_utf8(c.bytes()?.to_vec())
                    .map_err(|_| invalid("udpPacket source is not UTF-8"))?;
            }
            2 => p.payload = c.bytes()?.to_vec(),
            n => return Err(invalid(format!("unexpected udpPacket field {n}"))),
        }
    }
}

/// Read the next gob uint from a stream. `None` on a clean end of stream before its first byte.
async fn read_uint<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Option<u64>> {
    let mut first = [0u8; 1];
    if r.read(&mut first).await? == 0 {
        return Ok(None);
    }
    if first[0] < 0x80 {
        return Ok(Some(u64::from(first[0])));
    }
    let n = usize::from(first[0].wrapping_neg());
    if !(1..=8).contains(&n) {
        return Err(invalid(format!("bad gob uint length byte {:#x}", first[0])));
    }
    let mut buf = [0u8; 8];
    r.read_exact(&mut buf[8 - n..]).await?;
    Ok(Some(u64::from_be_bytes(buf)))
}

/// Read the next packet from a gob stream, skipping type definitions. `Ok(None)` is a clean end
/// of stream (between messages); a stream cut mid-message is an error.
pub async fn read_packet<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Option<Packet>> {
    loop {
        let Some(len) = read_uint(r).await? else {
            return Ok(None);
        };
        if len > MAX_MESSAGE {
            return Err(invalid("gob message too big"));
        }
        // Grow as bytes arrive, so a bogus length cannot reserve memory up front.
        let mut body = Vec::new();
        let got = r.take(len).read_to_end(&mut body).await?;
        if (got as u64) < len {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let mut c = Cursor(&body);
        if c.int()? < 0 {
            continue; // type definition
        }
        let p = decode_value(Cursor(c.0))?;
        return Ok(Some(p));
    }
}
