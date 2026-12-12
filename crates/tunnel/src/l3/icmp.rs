//! The ICMP errors a node writes itself (decision 0019 §7): ICMPv6 "packet too big" for a
//! packet over its lane's budget, so the kernel that sent it lowers its path MTU. The error
//! is generated at the TUN, so nothing on the way can filter it.

use std::net::{IpAddr, Ipv6Addr};

use chisel_core::vpn::icmp::icmpv6_packet;

use super::MIN_MTU;
use super::header::parse;

const HEADER: usize = 40;
const PACKET_TOO_BIG: u8 = 2;
/// ICMPv6 types below this are errors.
const FIRST_INFORMATIONAL: u8 = 128;

/// The "packet too big" answering `packet`, which is over `mtu`: from its destination to its
/// source, quoting as much of it as 1280 bytes hold. `None` when there is to be no answer
/// (RFC 4443 §2.4): it is not a valid IPv6 packet, it is itself an ICMPv6 error, or its
/// source or destination is not one host. IPv4 is slice L4's.
pub fn too_big(packet: &[u8], mtu: u32) -> Option<Vec<u8>> {
    let parsed = parse(packet).ok()?;
    let (IpAddr::V6(src), IpAddr::V6(dst)) = (parsed.src, parsed.dst) else {
        return None;
    };
    let one_host = |a: Ipv6Addr| !a.is_unspecified() && !a.is_multicast();
    let error = matches!(parsed.icmp, Some((kind, _)) if kind < FIRST_INFORMATIONAL);
    if error || !one_host(src) || !one_host(dst) {
        return None;
    }
    let quoted = &packet[..packet.len().min(MIN_MTU - HEADER - 8)];
    let mut body = vec![PACKET_TOO_BIG, 0, 0, 0];
    body.extend_from_slice(&mtu.to_be_bytes());
    body.extend_from_slice(quoted);
    Some(icmpv6_packet(dst, src, body))
}
