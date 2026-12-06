//! The VPN's ICMP egress (decision 0007 §4): echo requests that passed policy on a packet
//! channel are sent from unprivileged ICMP sockets, and the replies go back to the client
//! as IP packets with its own identifier and address restored.

use chisel_core::log::Logger;

use crate::vpn::{Egress, stub_egress};

/// The egress of a `--vpn` server, logging to `log`.
pub fn egress(_log: Logger) -> Egress {
    stub_egress()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identities::Principal;
    use crate::session::tests::captured;
    use crate::vpn::PacketPipe;
    use chisel_core::vpn::icmp::{Echo, reply_packet};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use std::time::Duration;

    /// Whether this platform gives this process unprivileged ICMP sockets: not on Windows,
    /// always on macOS, and on Linux when its group is in `net.ipv4.ping_group_range`. Read
    /// from the system, not from the code under test.
    fn ping_sockets_expected() -> bool {
        if cfg!(windows) {
            return false;
        }
        if !cfg!(target_os = "linux") {
            return true;
        }
        let range = std::fs::read_to_string("/proc/sys/net/ipv4/ping_group_range").unwrap();
        let bounds: Vec<u64> = range
            .split_whitespace()
            .map(|n| n.parse().unwrap())
            .collect();
        let gid = std::process::Command::new("id").arg("-g").output().unwrap();
        let gid: u64 = String::from_utf8(gid.stdout)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        (bounds[0]..=bounds[1]).contains(&gid)
    }

    fn principal() -> Principal {
        Principal {
            name: "alice".into(),
            fingerprint: "SHA256:test".into(),
        }
    }

    /// An echo request packet from the client's `src` to `dst`, ICMP checksum left zero
    /// (the kernel fills it in for the socket).
    fn ping(src: IpAddr, dst: IpAddr, id: u16, seq: u16, data: &[u8]) -> Vec<u8> {
        let mut message = vec![0u8; 8];
        message[4..6].copy_from_slice(&id.to_be_bytes());
        message[6..8].copy_from_slice(&seq.to_be_bytes());
        message.extend_from_slice(data);
        match (src, dst) {
            (IpAddr::V4(s), IpAddr::V4(d)) => {
                message[0] = 8;
                let mut p = vec![0u8; 20];
                p[0] = 0x45;
                p[2..4].copy_from_slice(&u16::try_from(20 + message.len()).unwrap().to_be_bytes());
                p[8] = 64;
                p[9] = 1;
                p[12..16].copy_from_slice(&s.octets());
                p[16..20].copy_from_slice(&d.octets());
                p.extend_from_slice(&message);
                p
            }
            (IpAddr::V6(s), IpAddr::V6(d)) => {
                message[0] = 128;
                let mut p = vec![0u8; 40];
                p[0] = 0x60;
                p[4..6].copy_from_slice(&u16::try_from(message.len()).unwrap().to_be_bytes());
                p[6] = 58;
                p[7] = 64;
                p[8..24].copy_from_slice(&s.octets());
                p[24..40].copy_from_slice(&d.octets());
                p.extend_from_slice(&message);
                p
            }
            _ => panic!("mixed families"),
        }
    }

    /// Ping `host` from the client address `client` through a fresh egress: where ICMP
    /// sockets exist, the reply comes back to the client with its identifier; elsewhere
    /// (Windows, Linux without ping sockets for this group) the egress says once why it
    /// takes no packets, and takes none (0007 §4).
    async fn ping_through_the_egress(client: IpAddr, host: IpAddr) {
        let (log, lines) = captured();
        let PacketPipe {
            to_egress,
            mut from_egress,
        } = egress(log)(&principal());
        let request = ping(client, host, 0x1234, 7, b"hello");
        if ping_sockets_expected() {
            to_egress.send(request).await.unwrap();
            let reply = tokio::time::timeout(Duration::from_secs(5), from_egress.recv())
                .await
                .expect("a reply within 5s")
                .expect("the egress is open");
            let want = Echo {
                src: host,
                dst: client,
                id: 0x1234,
                seq: 7,
                data: b"hello".to_vec(),
            };
            assert_eq!(reply, reply_packet(&want));
        } else {
            assert!(to_egress.send(request).await.is_err(), "the egress took it");
            let lines = lines.lock().unwrap().clone();
            assert!(
                lines
                    .iter()
                    .any(|l| l.contains("vpn: ICMP echo is unsupported on this server: ")),
                "{lines:#?}"
            );
        }
    }

    #[tokio::test]
    async fn an_ipv4_ping_is_answered_or_refused_as_documented() {
        let client = IpAddr::V4(Ipv4Addr::new(100, 64, 0, 7));
        ping_through_the_egress(client, Ipv4Addr::LOCALHOST.into()).await;
    }

    #[tokio::test]
    async fn an_ipv6_ping_is_answered_or_refused_as_documented() {
        let client = IpAddr::V6(Ipv6Addr::new(0xfd7a, 0, 0, 0, 0, 0, 0, 7));
        ping_through_the_egress(client, Ipv6Addr::LOCALHOST.into()).await;
    }

    /// Two clients pinging the same host with the same identifier each get their own reply;
    /// without ICMP sockets, neither ping is taken.
    #[tokio::test]
    async fn replies_go_to_the_client_that_asked() {
        let PacketPipe {
            to_egress,
            mut from_egress,
        } = egress(crate::log::stderr())(&principal());
        let host = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let (a, b) = (
            IpAddr::V4(Ipv4Addr::new(100, 64, 0, 7)),
            IpAddr::V4(Ipv4Addr::new(100, 64, 0, 8)),
        );
        if !ping_sockets_expected() {
            assert!(to_egress.send(ping(a, host, 9, 1, b"a")).await.is_err());
            return;
        }
        to_egress.send(ping(a, host, 9, 1, b"a")).await.unwrap();
        to_egress.send(ping(b, host, 9, 1, b"b")).await.unwrap();
        let mut got = Vec::new();
        for _ in 0..2 {
            got.push(
                tokio::time::timeout(Duration::from_secs(5), from_egress.recv())
                    .await
                    .unwrap()
                    .unwrap(),
            );
        }
        got.sort();
        let mut want: Vec<Vec<u8>> = [(a, b"a"), (b, b"b")]
            .iter()
            .map(|(dst, data)| {
                reply_packet(&Echo {
                    src: host,
                    dst: *dst,
                    id: 9,
                    seq: 1,
                    data: data.to_vec(),
                })
            })
            .collect();
        want.sort();
        assert_eq!(got, want);
    }
}
