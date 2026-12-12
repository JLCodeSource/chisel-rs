//! The header validator, the source check and the protocol filter (decision 0019 §6.1 to §6.3).

use std::net::IpAddr;

use chisel_core::prefix::Prefix;

/// TCP's IP protocol number.
pub const TCP: u8 = 6;
/// UDP's IP protocol number.
pub const UDP: u8 = 17;
/// ICMP's IP protocol number (IPv4 only).
pub const ICMP: u8 = 1;
/// ICMPv6's next-header number (IPv6 only).
pub const ICMPV6: u8 = 58;

/// Why a packet was dropped. Each is counted on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DropReason {
    /// Does not parse: bad version, lengths that disagree, a truncated header.
    Malformed,
    /// IPv4 options (and so source routing).
    Options,
    /// Any fragment, first or not.
    Fragment,
    /// An IPv6 routing header.
    RoutingHeader,
    /// A source address the session was not assigned.
    Spoofed,
    /// A protocol, or an ICMP type, the session does not carry.
    Protocol,
    /// Toward the peer: not a reply to a flow it started.
    Unsolicited,
}

impl DropReason {
    /// Every reason, in a fixed order.
    pub const ALL: [DropReason; 7] = [
        DropReason::Malformed,
        DropReason::Options,
        DropReason::Fragment,
        DropReason::RoutingHeader,
        DropReason::Spoofed,
        DropReason::Protocol,
        DropReason::Unsolicited,
    ];

    /// A short name for logs and counters.
    pub fn name(self) -> &'static str {
        todo!()
    }
}

/// A packet's header, validated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub src: IpAddr,
    pub dst: IpAddr,
    /// The upper-layer protocol: the IPv4 protocol, or the IPv6 next header after the
    /// extension headers.
    pub proto: u8,
    /// TCP/UDP ports; for an ICMP echo the identifier, request as `(id, 0)` and reply as `(0, id)`
    /// so a reply is the reverse of its request; 0 otherwise.
    pub src_port: u16,
    pub dst_port: u16,
    /// The ICMP or ICMPv6 type and code.
    pub icmp: Option<(u8, u8)>,
    /// For an ICMP error: the packet it quotes, as `(proto, src, src_port, dst, dst_port)`.
    pub quoted: Option<Tuple>,
    /// Where the upper-layer header starts.
    pub l4_offset: usize,
}

/// A flow's 5-tuple as one packet shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Tuple {
    pub proto: u8,
    pub src: IpAddr,
    pub src_port: u16,
    pub dst: IpAddr,
    pub dst_port: u16,
}

/// Validates `packet`'s header (§6.1): bounded work, no checksum.
pub fn parse(packet: &[u8]) -> Result<Parsed, DropReason> {
    let _ = packet;
    todo!()
}

/// The addresses a session's peer may send from (§6.2).
#[derive(Debug, Clone, Default)]
pub struct Sources(Vec<Prefix>);

impl Sources {
    /// The assigned addresses and accepted offers' prefixes.
    pub fn new(prefixes: Vec<Prefix>) -> Sources {
        Sources(prefixes)
    }

    /// Whether the peer may send from `ip`.
    pub fn allows(&self, ip: IpAddr) -> bool {
        let _ = ip;
        todo!()
    }
}

/// The protocols a session carries (§6.3).
#[derive(Debug, Clone, Default)]
pub struct Protocols {
    extra: Vec<u8>,
}

impl Protocols {
    /// TCP, UDP, ICMP and ICMPv6, plus the IP protocol numbers in `extra` (an identity's
    /// `vpn.protocols`).
    pub fn with_extra(extra: &[u8]) -> Protocols {
        Protocols {
            extra: extra.to_vec(),
        }
    }

    /// Whether the session carries `packet`'s protocol (and ICMP type).
    pub fn check(&self, packet: &Parsed) -> Result<(), DropReason> {
        let _ = packet;
        todo!()
    }
}
