//! Names through the VPN (0007 §3): the client asks a granted resolver as a `vpn-udp@D` flow,
//! so a resolver is reached like any other destination, under the same policy. Only what a
//! proxy needs: `A` and `AAAA` questions, and the addresses in their answers.

use std::io;
use std::net::IpAddr;
use std::ops::Range;
use std::time::Duration;

use chisel_core::vpn::{Datagram, DatagramReader, encode_datagram};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream};

/// The `A` record type: IPv4 addresses.
pub(crate) const A: u16 = 1;
/// The `AAAA` record type: IPv6 addresses.
pub(crate) const AAAA: u16 = 28;

/// A recursive DNS question for `name`'s records of type `qtype`, with `id`.
pub(crate) fn query(id: u16, name: &str, qtype: u16) -> io::Result<Vec<u8>> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid name {name:?}"),
        )
    };
    let trimmed = name.strip_suffix('.').unwrap_or(name);
    if trimmed.is_empty() || trimmed.len() > 253 {
        return Err(invalid());
    }
    // Header: the id, recursion desired, one question.
    let mut q = Vec::with_capacity(18 + trimmed.len());
    q.extend_from_slice(&id.to_be_bytes());
    q.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in trimmed.split('.') {
        let len = u8::try_from(label.len()).map_err(|_| invalid())?;
        if len == 0 || len > 63 {
            return Err(invalid());
        }
        q.push(len);
        q.extend_from_slice(label.as_bytes());
    }
    q.push(0);
    q.extend_from_slice(&qtype.to_be_bytes());
    q.extend_from_slice(&[0, 1]);
    Ok(q)
}

/// The addresses a response to question `id` of type `qtype` answers with; `None` if
/// `response` is not one (another id, not a response, malformed).
pub(crate) fn answers(response: &[u8], id: u16, qtype: u16) -> Option<Vec<IpAddr>> {
    let header = response.get(..12)?;
    if u16::from_be_bytes([header[0], header[1]]) != id || header[2] & 0x80 == 0 {
        return None;
    }
    if header[3] & 0x0f != 0 {
        // NXDOMAIN, or the resolver failed: no addresses.
        return Some(Vec::new());
    }
    let records = u16::from_be_bytes([header[6], header[7]]);
    let mut at = skip_questions(response)?;
    let mut found = Vec::new();
    for _ in 0..records {
        let record = record(response, at)?;
        at = record.data.end;
        let data = &response[record.data];
        if record.rtype != qtype || record.class != 1 {
            continue;
        }
        if let Ok(v4) = <[u8; 4]>::try_from(data) {
            found.push(IpAddr::from(v4));
        } else if let Ok(v6) = <[u8; 16]>::try_from(data) {
            found.push(IpAddr::from(v6));
        }
    }
    Some(found)
}

/// Where the first record of `message` starts: past its header and questions.
fn skip_questions(message: &[u8]) -> Option<usize> {
    let count = u16::from_be_bytes([*message.get(4)?, *message.get(5)?]);
    (0..count).try_fold(12, |at, _| Some(skip_name(message, at)? + 4))
}

/// A resource record: what it is, and where in its message its data lies.
struct Record {
    rtype: u16,
    class: u16,
    data: Range<usize>,
}

/// The record at `at`, whole: `None` when `message` ends first.
fn record(message: &[u8], at: usize) -> Option<Record> {
    let at = skip_name(message, at)?;
    let fixed = message.get(at..at + 10)?;
    let len = usize::from(u16::from_be_bytes([fixed[8], fixed[9]]));
    let data = at + 10..at + 10 + len;
    message.get(data.clone())?;
    Some(Record {
        rtype: u16::from_be_bytes([fixed[0], fixed[1]]),
        class: u16::from_be_bytes([fixed[2], fixed[3]]),
        data,
    })
}

/// Where the name at `at` ends: its labels, then a zero or a compression pointer.
fn skip_name(message: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let len = *message.get(at)?;
        match len {
            0 => return Some(at + 1),
            l if l & 0xc0 == 0xc0 => {
                message.get(at + 1)?;
                return Some(at + 2);
            }
            l => at += 1 + usize::from(l),
        }
    }
}

/// Rewrites, in place, the address of every `A` and `AAAA` record of the response `message`
/// by `map`, which keeps the family (0013 §17.3). Anything else, and a message that does not
/// parse from there on, is left as it is.
pub(crate) fn rewrite_addresses(message: &mut [u8], map: impl Fn(IpAddr) -> IpAddr) {
    // `None`: the message ended early, with nothing more to rewrite.
    let _ = rewrite_records(message, &map);
}

fn rewrite_records(message: &mut [u8], map: &impl Fn(IpAddr) -> IpAddr) -> Option<()> {
    let header: [u8; 12] = message.get(..12)?.try_into().ok()?;
    if header[2] & 0x80 == 0 {
        return Some(());
    }
    let count = |at: usize| u16::from_be_bytes([header[at], header[at + 1]]);
    let mut at = skip_questions(message)?;
    for _ in 0..u32::from(count(6)) + u32::from(count(8)) + u32::from(count(10)) {
        let Record { rtype, class, data } = record(message, at)?;
        at = data.end;
        let data = &mut message[data];
        if class != 1 {
            continue;
        }
        if rtype == A
            && let Ok(v4) = <&mut [u8; 4]>::try_from(&mut *data)
            && let IpAddr::V4(new) = map(IpAddr::from(*v4))
        {
            *v4 = new.octets();
        } else if rtype == AAAA
            && let Ok(v6) = <&mut [u8; 16]>::try_from(data)
            && let IpAddr::V6(new) = map(IpAddr::from(*v6))
        {
            *v6 = new.octets();
        }
    }
    Some(())
}

/// `flow`, a DNS flow, with the addresses in what is written to it rewritten by `map`: DNS
/// over UDP (one `vpn-udp@D` frame per datagram) and over TCP frame a message alike, with a
/// `u16` length.
pub(crate) fn rewritten<S>(
    flow: S,
    map: impl Fn(IpAddr) -> IpAddr + Send + Sync + 'static,
) -> DuplexStream
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (near, far) = tokio::io::duplex(64 * 1024);
    tokio::spawn(async move {
        let (mut from_flow, mut to_flow) = tokio::io::split(flow);
        let (mut from_far, mut to_far) = tokio::io::split(near);
        let questions = async {
            let _ = tokio::io::copy(&mut from_flow, &mut to_far).await;
            let _ = to_far.shutdown().await;
            std::future::pending::<()>().await;
        };
        let answers = async {
            let mut reader = DatagramReader::new(usize::from(u16::MAX));
            let mut buf = vec![0u8; 16 * 1024];
            while let Ok(n @ 1..) = from_far.read(&mut buf).await {
                reader.push(&buf[..n]);
                while let Some(Datagram::Data(mut message)) = reader.next_datagram() {
                    rewrite_addresses(&mut message, &map);
                    let mut frame = Vec::with_capacity(2 + message.len());
                    encode_datagram(&message, &mut frame);
                    if to_flow.write_all(&frame).await.is_err() || to_flow.flush().await.is_err() {
                        return;
                    }
                }
            }
        };
        // The flow stays open for answers after the questions end, never the other way.
        tokio::select! {
            () = questions => {}
            () = answers => {}
        }
        let _ = to_flow.shutdown().await;
    });
    far
}

/// `name`'s addresses, asked of the resolver at the other end of `flow` (a `vpn-udp@D`
/// stream) within `wait`: its `A` and `AAAA` answers, IPv4 first.
pub(crate) async fn lookup<S>(flow: S, name: &str, wait: Duration) -> io::Result<Vec<IpAddr>>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    // Distinct ids per lookup; the flow is this lookup's own, so they need not be secret.
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos() as u16);
    let questions = [(id, A), (id.wrapping_add(1), AAAA)];
    let (mut from_resolver, mut to_resolver) = tokio::io::split(flow);
    let mut out = Vec::new();
    for (id, qtype) in questions {
        encode_datagram(&query(id, name, qtype)?, &mut out);
    }
    to_resolver.write_all(&out).await?;
    let mut found: [Option<Vec<IpAddr>>; 2] = [None, None];
    let gather = async {
        let mut reader = DatagramReader::new(MAX_RESPONSE);
        let mut buf = vec![0u8; MAX_RESPONSE];
        while found.iter().any(Option::is_none) {
            match from_resolver.read(&mut buf).await? {
                0 => break,
                n => reader.push(&buf[..n]),
            }
            while let Some(datagram) = reader.next_datagram() {
                let Datagram::Data(response) = datagram else {
                    continue;
                };
                for (slot, (id, qtype)) in found.iter_mut().zip(questions) {
                    if slot.is_none() {
                        *slot = answers(&response, id, qtype);
                    }
                }
            }
        }
        Ok::<_, io::Error>(())
    };
    let ended = tokio::time::timeout(wait, gather).await;
    if found.iter().all(Option::is_none) {
        return Err(match ended {
            Ok(Err(e)) => e,
            _ => io::Error::new(io::ErrorKind::TimedOut, format!("lookup {name}: no answer")),
        });
    }
    Ok(found.into_iter().flatten().flatten().collect())
}

/// `name`'s addresses, asked of the resolver at `resolver` over plain UDP within `wait`: its
/// `A` and `AAAA` answers, IPv4 first. For the owner of an offer, which resolves with its own
/// network's resolver (0013 §15.2), not through a VPN flow.
pub(crate) async fn lookup_udp(
    resolver: std::net::SocketAddr,
    name: &str,
    wait: Duration,
) -> io::Result<Vec<IpAddr>> {
    let bind = if resolver.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let socket = tokio::net::UdpSocket::bind(bind).await?;
    socket.connect(resolver).await?;
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos() as u16);
    let questions = [(id, A), (id.wrapping_add(1), AAAA)];
    for (id, qtype) in questions {
        socket.send(&query(id, name, qtype)?).await?;
    }
    let mut found: [Option<Vec<IpAddr>>; 2] = [None, None];
    let gather = async {
        let mut buf = vec![0u8; MAX_RESPONSE];
        while found.iter().any(Option::is_none) {
            let n = socket.recv(&mut buf).await?;
            for (slot, (id, qtype)) in found.iter_mut().zip(questions) {
                if slot.is_none() {
                    *slot = answers(&buf[..n], id, qtype);
                }
            }
        }
        Ok::<_, io::Error>(())
    };
    let ended = tokio::time::timeout(wait, gather).await;
    if found.iter().all(Option::is_none) {
        return Err(match ended {
            Ok(Err(e)) => e,
            _ => io::Error::new(io::ErrorKind::TimedOut, format!("lookup {name}: no answer")),
        });
    }
    Ok(found.into_iter().flatten().flatten().collect())
}

/// The largest DNS response over UDP this lookup reads (EDNS's usual buffer).
const MAX_RESPONSE: usize = 4096;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_asks_one_recursive_question() {
        let q = query(0x1234, "db.example.org", A).unwrap();
        let mut want = vec![0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];
        for label in ["db", "example", "org"] {
            want.push(u8::try_from(label.len()).unwrap());
            want.extend_from_slice(label.as_bytes());
        }
        want.extend_from_slice(&[0, 0, 1, 0, 1]);
        assert_eq!(q, want);
        assert_eq!(query(1, "example.org.", AAAA).unwrap()[13..20], *b"example");
    }

    #[test]
    fn bad_names_are_refused() {
        for name in [
            "",
            "a..b",
            &"x".repeat(64),
            &format!("{}.org", "a.".repeat(130)),
        ] {
            let err = query(1, name, A).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{name:?}");
        }
    }

    /// A response to `q` with `records` (type, data) as answers, the name compressed.
    fn response(q: &[u8], rcode: u8, records: &[(u16, &[u8])]) -> Vec<u8> {
        let mut r = q.to_vec();
        r[2] = 0x81;
        r[3] = 0x80 | rcode;
        r[6..8].copy_from_slice(&u16::try_from(records.len()).unwrap().to_be_bytes());
        for (rtype, data) in records {
            r.extend_from_slice(&[0xc0, 12]);
            r.extend_from_slice(&rtype.to_be_bytes());
            r.extend_from_slice(&[0, 1, 0, 0, 0, 60]);
            r.extend_from_slice(&u16::try_from(data.len()).unwrap().to_be_bytes());
            r.extend_from_slice(data);
        }
        r
    }

    #[test]
    fn answers_are_the_addresses_of_the_asked_type() {
        let q = query(7, "db.example.org", A).unwrap();
        let cname: &[u8] = &[2, b'x', b'y', 0xc0, 12];
        let r = response(
            &q,
            0,
            &[(5, cname), (A, &[10, 0, 0, 5]), (A, &[10, 0, 0, 6])],
        );
        assert_eq!(
            answers(&r, 7, A),
            Some(vec![
                "10.0.0.5".parse().unwrap(),
                "10.0.0.6".parse().unwrap()
            ])
        );
        let q6 = query(8, "db.example.org", AAAA).unwrap();
        let six: [u8; 16] = "fd00::5".parse::<std::net::Ipv6Addr>().unwrap().octets();
        assert_eq!(
            answers(&response(&q6, 0, &[(AAAA, &six)]), 8, AAAA),
            Some(vec!["fd00::5".parse().unwrap()])
        );
    }

    #[test]
    fn other_responses_are_not_answers() {
        let q = query(7, "db.example.org", A).unwrap();
        let r = response(&q, 0, &[(A, &[10, 0, 0, 5])]);
        assert_eq!(answers(&r, 8, A), None, "another question's");
        assert_eq!(answers(&q, 7, A), None, "a question, not a response");
        assert_eq!(answers(&r[..r.len() - 2], 7, A), None, "truncated");
        assert_eq!(
            answers(&response(&q, 3, &[]), 7, A),
            Some(vec![]),
            "NXDOMAIN"
        );
    }

    /// `lookup` asks for both families over the flow and gathers the answers.
    #[tokio::test]
    async fn lookup_asks_the_resolver_over_the_flow() {
        let (client, mut resolver) = tokio::io::duplex(4096);
        tokio::spawn(async move {
            let mut reader = DatagramReader::new(4096);
            let mut buf = [0u8; 4096];
            loop {
                let Ok(n @ 1..) = resolver.read(&mut buf).await else {
                    return;
                };
                reader.push(&buf[..n]);
                while let Some(Datagram::Data(q)) = reader.next_datagram() {
                    let qtype = u16::from_be_bytes([q[q.len() - 4], q[q.len() - 3]]);
                    let records: Vec<(u16, &[u8])> = if qtype == A {
                        vec![(A, &[10, 0, 0, 5])]
                    } else {
                        vec![]
                    };
                    let mut out = Vec::new();
                    encode_datagram(&response(&q, 0, &records), &mut out);
                    resolver.write_all(&out).await.unwrap();
                }
            }
        });
        let found = lookup(client, "db.example.org", Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(found, vec!["10.0.0.5".parse::<IpAddr>().unwrap()]);
    }

    /// 0013 §17.3: every `A` and `AAAA` answer is rewritten in place; a question, another
    /// record type and a broken message are left as they are.
    #[test]
    fn address_records_of_a_response_are_rewritten_in_place() {
        let map = |ip: IpAddr| match ip.to_string().as_str() {
            "10.0.0.5" => "10.201.0.5".parse().unwrap(),
            "fd00::5" => "fd09::5".parse().unwrap(),
            _ => ip,
        };
        let q = query(7, "db.example.org", A).unwrap();
        let six: [u8; 16] = "fd00::5".parse::<std::net::Ipv6Addr>().unwrap().octets();
        let nine: [u8; 16] = "fd09::5".parse::<std::net::Ipv6Addr>().unwrap().octets();
        let cname: &[u8] = &[10, 0, 0, 5];
        let records: [(u16, &[u8]); 4] = [
            (5, cname),
            (A, &[10, 0, 0, 5]),
            (A, &[10, 0, 0, 6]),
            (AAAA, &six),
        ];
        let mut message = response(&q, 0, &records);
        rewrite_addresses(&mut message, map);
        let want: [(u16, &[u8]); 4] = [
            (5, cname),
            (A, &[10, 201, 0, 5]),
            (A, &[10, 0, 0, 6]),
            (AAAA, &nine),
        ];
        assert_eq!(message, response(&q, 0, &want));

        for untouched in [q.clone(), message[..message.len() - 3].to_vec(), vec![0; 5]] {
            let mut copy = untouched.clone();
            rewrite_addresses(&mut copy, |_| "9.9.9.9".parse().unwrap());
            if untouched.len() > q.len() {
                assert_eq!(copy.len(), untouched.len());
            } else {
                assert_eq!(copy, untouched);
            }
        }
    }
}
