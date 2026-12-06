//! ICMP echo on the VPN's packet channel (decision 0007 §4): the echo request in a client's
//! IP packet, the message the server sends for it on an unprivileged ICMP socket, the reply
//! read back from that socket, and the IP packet that carries the reply to the client.

use std::net::IpAddr;

/// An echo request or reply: the addresses of the IP packet that carries it, and its ICMP
/// identifier, sequence number and data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Echo {
    pub src: IpAddr,
    pub dst: IpAddr,
    pub id: u16,
    pub seq: u16,
    pub data: Vec<u8>,
}

/// The echo request `packet` carries: ICMP type 8 (IPv4) or ICMPv6 type 128, code 0, in an
/// unfragmented packet with no IPv6 extension headers; `None` for anything else.
pub fn echo_request(_packet: &[u8]) -> Option<Echo> {
    None
}

/// The ICMP message to send for `echo` on an ICMP datagram socket.
pub fn request_message(_echo: &Echo) -> Vec<u8> {
    Vec::new()
}

/// The identifier, sequence number and data of an echo reply read from an ICMP datagram
/// socket; `None` for any other message.
pub fn echo_reply(_message: &[u8], _v6: bool) -> Option<(u16, u16, &[u8])> {
    None
}

/// The IP packet that carries `echo`, a reply, to the client: from `echo.src` (the host
/// that answered) to `echo.dst` (the client's address).
pub fn reply_packet(_echo: &Echo) -> Vec<u8> {
    Vec::new()
}

/// The Internet checksum (RFC 1071) of `chunks`, taken as one byte string.
pub fn checksum(_chunks: &[&[u8]]) -> u16 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vpn::inspect;
    use std::net::{Ipv4Addr, Ipv6Addr};

    const CLIENT4: Ipv4Addr = Ipv4Addr::new(100, 64, 0, 7);
    const HOST4: Ipv4Addr = Ipv4Addr::new(10, 0, 0, 5);
    const CLIENT6: Ipv6Addr = Ipv6Addr::new(0xfd7a, 0, 0, 0, 0, 0, 0, 7);
    const HOST6: Ipv6Addr = Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 5);

    /// An IPv4 packet from `src` to `dst` with protocol `proto` and `payload`; header
    /// checksum left zero, which the reader does not check.
    fn ipv4(src: Ipv4Addr, dst: Ipv4Addr, proto: u8, payload: &[u8]) -> Vec<u8> {
        let mut p = vec![0u8; 20];
        p[0] = 0x45;
        p[2..4].copy_from_slice(&u16::try_from(20 + payload.len()).unwrap().to_be_bytes());
        p[8] = 64;
        p[9] = proto;
        p[12..16].copy_from_slice(&src.octets());
        p[16..20].copy_from_slice(&dst.octets());
        p.extend_from_slice(payload);
        p
    }

    fn ipv6(src: Ipv6Addr, dst: Ipv6Addr, next: u8, payload: &[u8]) -> Vec<u8> {
        let mut p = vec![0u8; 40];
        p[0] = 0x60;
        p[4..6].copy_from_slice(&u16::try_from(payload.len()).unwrap().to_be_bytes());
        p[6] = next;
        p[7] = 64;
        p[8..24].copy_from_slice(&src.octets());
        p[24..40].copy_from_slice(&dst.octets());
        p.extend_from_slice(payload);
        p
    }

    /// An ICMP message of `kind` and `code` with identifier, sequence and data; checksum
    /// zero (the reader does not check it).
    fn icmp(kind: u8, code: u8, id: u16, seq: u16, data: &[u8]) -> Vec<u8> {
        let mut m = vec![kind, code, 0, 0];
        m.extend_from_slice(&id.to_be_bytes());
        m.extend_from_slice(&seq.to_be_bytes());
        m.extend_from_slice(data);
        m
    }

    fn echo(src: IpAddr, dst: IpAddr) -> Echo {
        Echo {
            src,
            dst,
            id: 0x1234,
            seq: 7,
            data: b"hello".to_vec(),
        }
    }

    /// The IPv6 pseudo-header (RFC 8200 §8.1) for an ICMPv6 message of `len` bytes.
    fn pseudo_header(src: Ipv6Addr, dst: Ipv6Addr, len: usize) -> Vec<u8> {
        let mut h = Vec::new();
        h.extend_from_slice(&src.octets());
        h.extend_from_slice(&dst.octets());
        h.extend_from_slice(&u32::try_from(len).unwrap().to_be_bytes());
        h.extend_from_slice(&[0, 0, 0, 58]);
        h
    }

    /// RFC 1071 §3's worked example, and an odd length padded with a zero byte.
    #[test]
    fn the_checksum_is_rfc_1071s() {
        let example = [0x00, 0x01, 0xf2, 0x03, 0xf4, 0xf5, 0xf6, 0xf7];
        assert_eq!(checksum(&[&example]), !0xddf2);
        assert_eq!(checksum(&[&example[..3], &example[3..]]), !0xddf2);
        assert_eq!(checksum(&[&[0x01]]), !0x0100);
        assert_eq!(checksum(&[]), 0xffff);
    }

    #[test]
    fn an_ipv4_echo_request_is_read() {
        let packet = ipv4(CLIENT4, HOST4, 1, &icmp(8, 0, 0x1234, 7, b"hello"));
        assert_eq!(
            echo_request(&packet),
            Some(echo(CLIENT4.into(), HOST4.into()))
        );
        // Header options move the ICMP message; trailing bytes past the total length go.
        let mut with_options = packet.clone();
        with_options[0] = 0x46;
        with_options.splice(20..20, [1, 1, 1, 1]);
        with_options[2..4].copy_from_slice(&u16::try_from(packet.len() + 4).unwrap().to_be_bytes());
        with_options.extend_from_slice(b"pad");
        assert_eq!(
            echo_request(&with_options),
            Some(echo(CLIENT4.into(), HOST4.into()))
        );
    }

    #[test]
    fn an_ipv6_echo_request_is_read() {
        let packet = ipv6(CLIENT6, HOST6, 58, &icmp(128, 0, 0x1234, 7, b"hello"));
        assert_eq!(
            echo_request(&packet),
            Some(echo(CLIENT6.into(), HOST6.into()))
        );
    }

    /// Only echo requests are sent on (§4): replies, other types, other codes, fragments,
    /// other protocols, extension headers and short packets are not.
    #[test]
    fn anything_else_is_not_an_echo_request() {
        let message = icmp(8, 0, 1, 1, b"x");
        let mut fragment = ipv4(CLIENT4, HOST4, 1, &message);
        fragment[6] = 0x20; // more fragments
        let not_echo = [
            ipv4(CLIENT4, HOST4, 1, &icmp(0, 0, 1, 1, b"x")),
            ipv4(CLIENT4, HOST4, 1, &icmp(13, 0, 1, 1, b"x")),
            ipv4(CLIENT4, HOST4, 1, &icmp(8, 1, 1, 1, b"x")),
            ipv4(CLIENT4, HOST4, 6, &message),
            fragment,
            ipv4(CLIENT4, HOST4, 1, &message[..7]),
            ipv6(CLIENT6, HOST6, 58, &icmp(129, 0, 1, 1, b"x")),
            ipv6(CLIENT6, HOST6, 0, &message),
            vec![0x45; 10],
            Vec::new(),
        ];
        for packet in not_echo {
            assert_eq!(echo_request(&packet), None, "{packet:?}");
        }
    }

    /// The message for the socket is the ICMP header and data. IPv4's carries its checksum;
    /// for ICMPv6 the kernel computes it, over a pseudo-header it alone knows the source of.
    #[test]
    fn the_request_message_is_the_icmp_header_and_data() {
        let v4 = request_message(&echo(CLIENT4.into(), HOST4.into()));
        assert_eq!(v4[..2], [8, 0]);
        assert_eq!(v4[4..], [0x12, 0x34, 0, 7, b'h', b'e', b'l', b'l', b'o']);
        assert_eq!(checksum(&[&v4]), 0, "{v4:?}");
        let v6 = request_message(&echo(CLIENT6.into(), HOST6.into()));
        assert_eq!(v6, icmp(128, 0, 0x1234, 7, b"hello"));
    }

    /// Linux's ICMP datagram sockets return the ICMP message; macOS's IPv4 ones put the IP
    /// header in front, which is skipped.
    #[test]
    fn an_echo_reply_is_read_from_the_socket() {
        let reply = icmp(0, 0, 0x4321, 7, b"hello");
        assert_eq!(echo_reply(&reply, false), Some((0x4321, 7, &b"hello"[..])));
        let with_header = ipv4(HOST4, CLIENT4, 1, &reply);
        assert_eq!(
            echo_reply(&with_header, false),
            Some((0x4321, 7, &b"hello"[..]))
        );
        let reply6 = icmp(129, 0, 0x4321, 9, b"six");
        assert_eq!(echo_reply(&reply6, true), Some((0x4321, 9, &b"six"[..])));
        for (message, v6) in [
            (icmp(8, 0, 1, 1, b"x"), false),
            (icmp(3, 3, 0, 0, b"x"), false),
            (icmp(0, 0, 1, 1, b"x"), true),
            (icmp(129, 0, 1, 1, b"x"), false),
            (vec![0, 0, 0], false),
        ] {
            assert_eq!(echo_reply(&message, v6), None, "{message:?} v6={v6}");
        }
    }

    /// The reply packet is a well-formed IPv4 packet (header and ICMP checksums verify) from
    /// the host to the client, with the client's identifier.
    #[test]
    fn the_ipv4_reply_packet_carries_the_echo_back() {
        let packet = reply_packet(&echo(HOST4.into(), CLIENT4.into()));
        let info = inspect(&packet).unwrap();
        assert_eq!(info.dst, IpAddr::from(CLIENT4));
        assert!(info.icmp);
        assert_eq!(packet[..2], [0x45, 0]);
        assert_eq!(
            usize::from(u16::from_be_bytes([packet[2], packet[3]])),
            packet.len()
        );
        assert_eq!(packet[8], 64);
        assert_eq!(packet[12..16], HOST4.octets());
        assert_eq!(checksum(&[&packet[..20]]), 0, "header checksum");
        let message = &packet[20..];
        assert_eq!(message[..2], [0, 0]);
        assert_eq!(
            message[4..],
            [0x12, 0x34, 0, 7, b'h', b'e', b'l', b'l', b'o']
        );
        assert_eq!(checksum(&[message]), 0, "ICMP checksum");
    }

    /// The IPv6 reply's ICMPv6 checksum covers the pseudo-header (RFC 4443 §2.3).
    #[test]
    fn the_ipv6_reply_packet_carries_the_echo_back() {
        let packet = reply_packet(&echo(HOST6.into(), CLIENT6.into()));
        let info = inspect(&packet).unwrap();
        assert_eq!(info.dst, IpAddr::from(CLIENT6));
        assert!(info.icmp);
        assert_eq!(packet[0] >> 4, 6);
        assert_eq!(
            usize::from(u16::from_be_bytes([packet[4], packet[5]])),
            packet.len() - 40
        );
        assert_eq!(packet[7], 64);
        assert_eq!(packet[8..24], HOST6.octets());
        let message = &packet[40..];
        assert_eq!(message[..2], [129, 0]);
        assert_eq!(
            message[4..],
            [0x12, 0x34, 0, 7, b'h', b'e', b'l', b'l', b'o']
        );
        let pseudo = pseudo_header(HOST6, CLIENT6, message.len());
        assert_eq!(checksum(&[&pseudo, message]), 0, "ICMPv6 checksum");
    }
}
