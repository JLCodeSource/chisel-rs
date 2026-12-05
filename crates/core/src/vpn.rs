//! VPN mode (decision 0007): the `vpn` capability and its wire names, the `vpn-setup@D`
//! request and reply, route grants, an identity's `vpn` policy, and the framing of the
//! `vpn-packets@D` channel. chisel-rs only: used only when `vpn` was agreed.

use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::extensions::Capability;

/// The `vpn` extension (0007 §2): version 1. Its request and channel are named
/// `<name>@<domain>`, so it is agreed only with a domain.
pub const CAPABILITY: Capability = Capability {
    name: "vpn",
    versions: &[1],
    wire_names: true,
};

/// The global request that sets the VPN up (0007 §2.1), before its `@<domain>`.
pub const SETUP: &str = "vpn-setup";
/// The packet channel (0007 §2.2), before its `@<domain>`.
pub const PACKETS: &str = "vpn-packets";
/// A TCP flow's channel (0007 §2.3), before its `@<domain>`.
pub const TCP: &str = "vpn-tcp";

/// `<name>@<domain>`, the wire name of `name` in a session whose domain is `domain`.
pub fn wire_name(name: &str, domain: &str) -> String {
    format!("{name}@{domain}")
}

/// The packet channel's MTU when the client asks for none (0007 §6).
pub const DEFAULT_MTU: usize = 1400;
/// The smallest packet-channel MTU: IPv6's minimum link MTU.
pub const MIN_MTU: usize = 1280;
/// The smallest frame: an IPv4 header.
pub const MIN_PACKET: usize = 20;

/// The packet-channel MTU granted for a request of `requested` (`0`: none asked for).
pub fn granted_mtu(requested: usize) -> usize {
    match requested {
        0 => DEFAULT_MTU,
        n => n.clamp(MIN_MTU, DEFAULT_MTU),
    }
}

/// An IPv4 or IPv6 prefix, `10.0.0.0/8`; a bare address is a prefix of one address. The
/// address has no bits set beyond the prefix length.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Prefix {
    addr: IpAddr,
    len: u8,
}

impl Prefix {
    /// Whether `ip` is in this prefix. An IPv4 prefix holds IPv4 addresses only.
    pub fn contains(&self, ip: IpAddr) -> bool {
        self.addr.is_ipv4() == ip.is_ipv4() && bits(ip) & self.mask() == bits(self.addr)
    }

    /// Whether every address of `other` is in this prefix.
    pub fn covers(&self, other: &Prefix) -> bool {
        self.len <= other.len && self.contains(other.addr)
    }

    /// Whether an allowlist entry of this prefix reaches `ip`: it contains `ip`, and if `ip`
    /// is a loopback, link-local or unspecified address, this prefix lies wholly within such
    /// a block, so `0.0.0.0/0` does not reach cloud metadata. Shared by VPN flows and
    /// mappings (decision 0011 §3, crs-t6dx).
    pub fn reaches(&self, ip: IpAddr) -> bool {
        self.contains(ip)
            && (!INTERNAL.iter().any(|b| b.contains(ip)) || INTERNAL.iter().any(|b| b.covers(self)))
    }

    fn width(addr: IpAddr) -> u8 {
        if addr.is_ipv4() { 32 } else { 128 }
    }

    /// The prefix's netmask, in the low bits for IPv4.
    fn mask(&self) -> u128 {
        let width = Prefix::width(self.addr);
        let all = if width == 32 {
            u128::from(u32::MAX)
        } else {
            u128::MAX
        };
        let host = u32::from(width - self.len);
        all.checked_shr(host).map_or(0, |m| m << host)
    }
}

impl FromStr for Prefix {
    type Err = String;

    fn from_str(s: &str) -> Result<Prefix, String> {
        Prefix::parse(s).map_err(|why| format!("invalid prefix {s:?}: {why}"))
    }
}

impl Prefix {
    /// Parses `s`; the error is the reason alone, without `s`.
    pub fn parse(s: &str) -> Result<Prefix, String> {
        let invalid = |why: &str| why.to_owned();
        let (addr, len) = match s.split_once('/') {
            Some((a, l)) => (a, Some(l)),
            None => (s, None),
        };
        let addr: IpAddr = addr.parse().map_err(|_| invalid("not an address"))?;
        let width = Prefix::width(addr);
        let len = match len {
            None => width,
            Some(l) => l
                .parse::<u8>()
                .ok()
                .filter(|l| *l <= width)
                .ok_or_else(|| invalid(&format!("prefix length must be 0 to {width}")))?,
        };
        let prefix = Prefix { addr, len };
        if bits(addr) & !prefix.mask() != 0 {
            return Err(invalid("address has bits set beyond the prefix length"));
        }
        Ok(prefix)
    }
}

/// `ip` as a number, IPv4 in the low 32 bits.
fn bits(ip: IpAddr) -> u128 {
    match ip {
        IpAddr::V4(a) => u128::from(u32::from(a)),
        IpAddr::V6(a) => u128::from(a),
    }
}

impl fmt::Display for Prefix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.addr, self.len)
    }
}

impl Serialize for Prefix {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Prefix {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Prefix, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// The routes granted for `requested` under `allow` (0007 §3): each requested prefix
/// narrowed to what `allow` covers, or all of `allow` when nothing was requested. Sorted,
/// without duplicates.
pub fn grant(requested: &[Prefix], allow: &[Prefix]) -> Vec<Prefix> {
    let mut routes: Vec<Prefix> = if requested.is_empty() {
        allow.to_vec()
    } else {
        // Two prefixes overlap only when one covers the other; the narrower is what both allow.
        requested
            .iter()
            .flat_map(|r| {
                allow.iter().filter_map(move |a| {
                    if a.covers(r) {
                        Some(*r)
                    } else if r.covers(a) {
                        Some(*a)
                    } else {
                        None
                    }
                })
            })
            .collect()
    };
    routes.sort();
    routes.dedup();
    routes
}

/// An identity's `vpn` entry in the identities file (0007 §7, 0006 §8): the prefixes it may
/// reach. Absent, or with an empty `allow`, the identity has no VPN.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VpnPolicy {
    pub allow: Vec<Prefix>,
}

impl VpnPolicy {
    /// Whether this policy lets a packet or flow reach `ip`. A loopback, link-local or
    /// unspecified address is reached only through a prefix that lies wholly within such a
    /// block: `0.0.0.0/0` does not reach cloud metadata (as for mappings, crs-10g.7).
    pub fn allows(&self, ip: IpAddr) -> bool {
        self.allow.iter().any(|p| p.reaches(ip))
    }
}

/// Loopback, link-local and unspecified addresses, IPv4-mapped ones included.
static INTERNAL: std::sync::LazyLock<Vec<Prefix>> = std::sync::LazyLock::new(|| {
    [
        "127.0.0.0/8",
        "169.254.0.0/16",
        "0.0.0.0/32",
        "::1/128",
        "::/128",
        "fe80::/10",
        "::ffff:127.0.0.0/104",
        "::ffff:169.254.0.0/112",
        "::ffff:0.0.0.0/128",
    ]
    .iter()
    .map(|b| b.parse().expect("a valid prefix"))
    .collect()
});

/// The extra data of a flow channel open, `vpn-tcp@D` or `vpn-udp@D` (0007 §2.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowOpen {
    /// Where the flow goes: an address, never a name.
    #[serde(rename = "Dst")]
    pub dst: SocketAddr,
    /// The client's end, for logs only: the server never routes by it.
    #[serde(rename = "Src", default, skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
}

/// The `vpn-setup@D` request payload (0007 §2.1).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupRequest {
    /// The prefixes the client would like to reach; empty asks for all the policy allows.
    #[serde(rename = "Routes", default)]
    pub routes: Vec<Prefix>,
    /// The client's packet-device MTU; `0` for none.
    #[serde(rename = "Mtu", default)]
    pub mtu: usize,
}

/// The `vpn-setup@D` success reply (0007 §2.1): what the server grants.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupReply {
    #[serde(rename = "Address4", default, skip_serializing_if = "Option::is_none")]
    pub address4: Option<Prefix>,
    #[serde(rename = "Address6", default, skip_serializing_if = "Option::is_none")]
    pub address6: Option<Prefix>,
    #[serde(rename = "Routes", default)]
    pub routes: Vec<Prefix>,
    /// The packet channel's MTU.
    #[serde(rename = "Mtu")]
    pub mtu: usize,
    #[serde(rename = "Dns", default, skip_serializing_if = "Vec::is_empty")]
    pub dns: Vec<IpAddr>,
}

/// One packet as a frame of the packet channel: `uint32` big-endian length, then the packet.
pub fn encode_frame(packet: &[u8], out: &mut Vec<u8>) {
    let len = u32::try_from(packet.len()).expect("a packet is at most an MTU");
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(packet);
}

/// A frame length outside `20..=MTU` (0007 §2.2): a bug in the peer, so the channel closes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameError {
    pub len: u64,
    pub mtu: usize,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "vpn packet frame length {} is outside {MIN_PACKET}..={}",
            self.len, self.mtu
        )
    }
}

impl std::error::Error for FrameError {}

/// Splits the packet channel's byte stream into packets: a frame may span reads, and one
/// read may hold several.
#[derive(Debug)]
pub struct FrameReader {
    buf: Vec<u8>,
    /// Where the unread bytes of `buf` start: packets are taken by moving it, and the
    /// consumed front is dropped only when more bytes arrive.
    start: usize,
    mtu: usize,
}

impl FrameReader {
    /// A reader that accepts packets of up to `mtu` bytes.
    pub fn new(mtu: usize) -> FrameReader {
        FrameReader {
            buf: Vec::new(),
            start: 0,
            mtu,
        }
    }

    /// Bytes read from the channel.
    pub fn push(&mut self, data: &[u8]) {
        self.buf.drain(..self.start);
        self.start = 0;
        self.buf.extend_from_slice(data);
    }

    /// The next whole packet, `None` until one has arrived, or the framing error.
    pub fn next_packet(&mut self) -> Result<Option<Vec<u8>>, FrameError> {
        let unread = &self.buf[self.start..];
        let Some(head) = unread.first_chunk::<4>() else {
            return Ok(None);
        };
        let len = u32::from_be_bytes(*head);
        let n = usize::try_from(len).unwrap_or(usize::MAX);
        if !(MIN_PACKET..=self.mtu).contains(&n) {
            return Err(FrameError {
                len: len.into(),
                mtu: self.mtu,
            });
        }
        let Some(packet) = unread.get(4..4 + n) else {
            return Ok(None);
        };
        let packet = packet.to_vec();
        self.start += 4 + n;
        Ok(Some(packet))
    }
}

/// What the server needs from an IP packet's header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacketInfo {
    pub dst: IpAddr,
    /// ICMP (IPv4) or ICMPv6: the only protocol the packet channel carries in v1 (§2.2).
    pub icmp: bool,
}

/// The header of `packet`, an IPv4 or IPv6 packet; `None` when it is neither, or too short.
pub fn inspect(packet: &[u8]) -> Option<PacketInfo> {
    const ICMP: u8 = 1;
    const ICMPV6: u8 = 58;
    match packet.first()? >> 4 {
        4 if packet.len() >= 20 => {
            let dst: [u8; 4] = packet[16..20].try_into().ok()?;
            Some(PacketInfo {
                dst: IpAddr::from(dst),
                icmp: packet[9] == ICMP,
            })
        }
        6 if packet.len() >= 40 => {
            let dst: [u8; 16] = packet[24..40].try_into().ok()?;
            Some(PacketInfo {
                dst: IpAddr::from(dst),
                icmp: packet[6] == ICMPV6,
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    fn p(s: &str) -> Prefix {
        s.parse().unwrap()
    }

    fn ps(list: &[&str]) -> Vec<Prefix> {
        list.iter().map(|s| p(s)).collect()
    }

    /// 0007 §2: `vpn`, version 1, with wire names of its own.
    #[test]
    fn the_vpn_capability_is_version_1_with_wire_names() {
        assert_eq!(CAPABILITY.name, "vpn");
        assert_eq!(CAPABILITY.versions, &[1]);
        const { assert!(CAPABILITY.wire_names) };
        assert_eq!(
            wire_name(SETUP, "jlcodesource.github.io"),
            "vpn-setup@jlcodesource.github.io"
        );
        assert_eq!(wire_name(PACKETS, "example.org"), "vpn-packets@example.org");
    }

    #[test]
    fn prefixes_parse_and_print() {
        assert_eq!(p("10.0.0.0/8").to_string(), "10.0.0.0/8");
        assert_eq!(p("10.1.2.3").to_string(), "10.1.2.3/32");
        assert_eq!(p("fd00::/8").to_string(), "fd00::/8");
        assert_eq!(p("::1").to_string(), "::1/128");
        assert_eq!(p("0.0.0.0/0").to_string(), "0.0.0.0/0");
    }

    #[test]
    fn bad_prefixes_are_refused() {
        let err = |s: &str| s.parse::<Prefix>().unwrap_err();
        assert_eq!(
            err("10.0.0.1/8"),
            "invalid prefix \"10.0.0.1/8\": address has bits set beyond the prefix length"
        );
        assert_eq!(
            err("10.0.0.0/33"),
            "invalid prefix \"10.0.0.0/33\": prefix length must be 0 to 32"
        );
        assert_eq!(
            err("fd00::/129"),
            "invalid prefix \"fd00::/129\": prefix length must be 0 to 128"
        );
        assert_eq!(err("host/8"), "invalid prefix \"host/8\": not an address");
        assert_eq!(
            err("10.0.0.0/x"),
            "invalid prefix \"10.0.0.0/x\": prefix length must be 0 to 32"
        );
    }

    #[test]
    fn a_prefix_contains_its_own_family_only() {
        let ten = p("10.0.0.0/8");
        assert!(ten.contains(IpAddr::V4(Ipv4Addr::new(10, 255, 0, 1))));
        assert!(!ten.contains(IpAddr::V4(Ipv4Addr::new(11, 0, 0, 1))));
        assert!(
            !ten.contains("::ffff:10.0.0.1".parse().unwrap()),
            "v4-mapped is IPv6"
        );
        assert!(p("0.0.0.0/0").contains(IpAddr::V4(Ipv4Addr::BROADCAST)));
        assert!(!p("0.0.0.0/0").contains(IpAddr::V6(Ipv6Addr::LOCALHOST)));
        assert!(p("::/0").contains(IpAddr::V6(Ipv6Addr::LOCALHOST)));
        assert!(p("fd00::/8").contains("fd12::1".parse().unwrap()));
        assert!(p("10.1.2.3").contains("10.1.2.3".parse().unwrap()));
        assert!(!p("10.1.2.3").contains("10.1.2.4".parse().unwrap()));
    }

    #[test]
    fn covers_is_containment_of_prefixes() {
        assert!(p("10.0.0.0/8").covers(&p("10.1.0.0/16")));
        assert!(p("10.0.0.0/8").covers(&p("10.0.0.0/8")));
        assert!(!p("10.1.0.0/16").covers(&p("10.0.0.0/8")));
        assert!(!p("10.0.0.0/8").covers(&p("fd00::/8")));
        assert!(p("::/0").covers(&p("fd00::/8")));
    }

    /// 0007 §3: routes are the requested ones intersected with policy, or the policy's when
    /// none were requested.
    #[test]
    fn routes_are_the_request_narrowed_to_policy() {
        let allow = ps(&["10.0.0.0/8", "192.168.1.0/24", "fd00::/8"]);
        assert_eq!(
            grant(&[], &allow),
            ps(&["10.0.0.0/8", "192.168.1.0/24", "fd00::/8"])
        );
        assert_eq!(
            grant(
                &ps(&["10.1.0.0/16", "192.168.0.0/16", "172.16.0.0/12"]),
                &allow
            ),
            ps(&["10.1.0.0/16", "192.168.1.0/24"]),
            "a narrower request is kept, a wider one is narrowed, an unrelated one is dropped"
        );
        assert_eq!(
            grant(&ps(&["0.0.0.0/0", "::/0"]), &allow),
            ps(&["10.0.0.0/8", "192.168.1.0/24", "fd00::/8"]),
            "full tunnel becomes what policy allows"
        );
        assert_eq!(
            grant(&ps(&["10.0.0.0/8", "10.0.0.0/8"]), &allow),
            ps(&["10.0.0.0/8"])
        );
        assert_eq!(grant(&ps(&["172.16.0.0/12"]), &allow), vec![]);
        assert_eq!(grant(&[], &[]), vec![]);
    }

    #[test]
    fn a_policy_allows_the_addresses_of_its_prefixes() {
        let policy = VpnPolicy {
            allow: ps(&["10.0.0.0/8", "fd00::/8"]),
        };
        assert!(policy.allows("10.9.8.7".parse().unwrap()));
        assert!(policy.allows("fd00::5".parse().unwrap()));
        assert!(!policy.allows("8.8.8.8".parse().unwrap()));
        assert!(!VpnPolicy { allow: vec![] }.allows("10.0.0.1".parse().unwrap()));
    }

    /// Loopback, link-local (cloud metadata at 169.254.169.254) and unspecified addresses
    /// are reached only through a prefix that lies wholly within them: `0.0.0.0/0` or
    /// `::/0` does not name them (as for mappings, crs-10g.7).
    #[test]
    fn internal_addresses_need_a_prefix_that_names_them() {
        let internal = [
            "127.0.0.1",
            "127.9.9.9",
            "169.254.169.254",
            "0.0.0.0",
            "::1",
            "::",
            "fe80::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
        ];
        let everything = VpnPolicy {
            allow: ps(&["0.0.0.0/0", "::/0"]),
        };
        for ip in internal {
            assert!(!everything.allows(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "8.8.8.8",
            "10.0.0.1",
            "2001:db8::1",
            "169.255.0.1",
            "126.0.0.1",
        ] {
            assert!(everything.allows(ip.parse().unwrap()), "{ip}");
        }
        let wide = VpnPolicy {
            allow: ps(&["0.0.0.0/1", "169.254.0.0/15", "fe80::/9"]),
        };
        for ip in ["127.0.0.1", "169.254.169.254", "fe80::1"] {
            assert!(!wide.allows(ip.parse().unwrap()), "{ip}");
        }
        let named = VpnPolicy {
            allow: ps(&[
                "127.0.0.0/8",
                "169.254.169.254/32",
                "0.0.0.0/32",
                "::1/128",
                "::/128",
                "fe80::/10",
                "::ffff:127.0.0.0/104",
                "::ffff:169.254.0.0/112",
            ]),
        };
        for ip in internal {
            assert!(named.allows(ip.parse().unwrap()), "{ip}");
        }
        assert!(!named.allows("169.254.0.1".parse().unwrap()));
    }

    /// 0007 §2.3: a flow open's JSON; `Src` is optional, and `Dst` an address with a port.
    #[test]
    fn flow_open_json() {
        let open: FlowOpen =
            serde_json::from_str(r#"{"Dst":"10.0.0.5:443","Src":"100.64.3.7:51123"}"#).unwrap();
        assert_eq!(open.dst, "10.0.0.5:443".parse().unwrap());
        assert_eq!(open.src.as_deref(), Some("100.64.3.7:51123"));
        let v6: FlowOpen = serde_json::from_str(r#"{"Dst":"[fd00::5]:22"}"#).unwrap();
        assert_eq!(v6.dst, "[fd00::5]:22".parse().unwrap());
        assert_eq!(
            serde_json::to_string(&v6).unwrap(),
            r#"{"Dst":"[fd00::5]:22"}"#
        );
        for bad in [
            r#"{"Dst":"example.com:443"}"#,
            r#"{"Dst":"10.0.0.5"}"#,
            "{}",
        ] {
            assert!(serde_json::from_str::<FlowOpen>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_policy_reads_from_json_strictly() {
        let policy: VpnPolicy = serde_json::from_str(r#"{"allow":["10.0.0.0/8"]}"#).unwrap();
        assert_eq!(policy.allow, ps(&["10.0.0.0/8"]));
        let err = serde_json::from_str::<VpnPolicy>(r#"{"allow":[],"routes":[]}"#).unwrap_err();
        assert!(err.to_string().contains("unknown field `routes`"), "{err}");
        let err = serde_json::from_str::<VpnPolicy>(r#"{"allow":["10.0.0.1/8"]}"#).unwrap_err();
        assert!(err.to_string().contains("bits set beyond"), "{err}");
    }

    /// 0007 §2.1: the request and reply JSON, field names as in the design.
    #[test]
    fn setup_request_and_reply_json() {
        let req: SetupRequest =
            serde_json::from_str(r#"{"Routes":["10.0.0.0/8"],"Mtu":1500}"#).unwrap();
        assert_eq!(
            req,
            SetupRequest {
                routes: ps(&["10.0.0.0/8"]),
                mtu: 1500
            }
        );
        assert_eq!(
            serde_json::from_str::<SetupRequest>("{}").unwrap(),
            SetupRequest::default(),
            "fields can be left out"
        );
        assert!(
            serde_json::from_str::<SetupRequest>(r#"{"Routes":["x"]}"#).is_err(),
            "a bad prefix fails the request"
        );
        let reply = SetupReply {
            routes: ps(&["10.0.0.0/8"]),
            mtu: 1400,
            ..SetupReply::default()
        };
        assert_eq!(
            serde_json::to_value(&reply).unwrap(),
            serde_json::json!({"Routes": ["10.0.0.0/8"], "Mtu": 1400}),
            "addresses and resolvers are left out when there are none"
        );
        let full = SetupReply {
            address4: Some(p("100.64.3.7/32")),
            address6: Some(p("fd7a::7/128")),
            routes: vec![],
            mtu: 1400,
            dns: vec!["10.0.0.53".parse().unwrap()],
        };
        let json = serde_json::to_string(&full).unwrap();
        assert_eq!(
            json,
            r#"{"Address4":"100.64.3.7/32","Address6":"fd7a::7/128","Routes":[],"Mtu":1400,"Dns":["10.0.0.53"]}"#
        );
        assert_eq!(serde_json::from_str::<SetupReply>(&json).unwrap(), full);
    }

    /// 0007 §6: default 1400, never below 1280 nor above the default.
    #[test]
    fn the_granted_mtu_is_between_1280_and_1400() {
        assert_eq!(granted_mtu(0), 1400);
        assert_eq!(granted_mtu(1500), 1400);
        assert_eq!(granted_mtu(1400), 1400);
        assert_eq!(granted_mtu(1300), 1300);
        assert_eq!(granted_mtu(576), 1280);
    }

    fn packet(len: usize, fill: u8) -> Vec<u8> {
        vec![fill; len]
    }

    #[test]
    fn a_frame_is_a_big_endian_length_then_the_packet() {
        let mut out = Vec::new();
        encode_frame(&packet(20, 7), &mut out);
        assert_eq!(&out[..4], &[0, 0, 0, 20]);
        assert_eq!(&out[4..], &packet(20, 7)[..]);
        encode_frame(&packet(300, 1), &mut out);
        assert_eq!(&out[24..28], &[0, 0, 1, 44], "frames append");
    }

    /// §2.2: a frame may span reads, and one read may carry several.
    #[test]
    fn frames_are_split_however_they_arrive() {
        let mut stream = Vec::new();
        for (len, fill) in [(20, 1), (1400, 2), (64, 3)] {
            encode_frame(&packet(len, fill), &mut stream);
        }
        for chunk in [1, 3, 7, 1000, stream.len()] {
            let mut reader = FrameReader::new(1400);
            let mut got = Vec::new();
            for piece in stream.chunks(chunk) {
                reader.push(piece);
                while let Some(p) = reader.next_packet().unwrap() {
                    got.push(p);
                }
            }
            assert_eq!(
                got,
                vec![packet(20, 1), packet(1400, 2), packet(64, 3)],
                "in chunks of {chunk}"
            );
        }
        let mut reader = FrameReader::new(1400);
        reader.push(&[0, 0]);
        assert_eq!(reader.next_packet(), Ok(None), "half a length");
    }

    /// §2.2: a length outside 20..=MTU is a framing error, not loss.
    #[test]
    fn a_length_outside_the_range_is_a_framing_error() {
        for (len, mtu) in [
            (19u32, 1400usize),
            (0, 1400),
            (1401, 1400),
            (u32::MAX, 1400),
            (1301, 1300),
        ] {
            let mut reader = FrameReader::new(mtu);
            reader.push(&len.to_be_bytes());
            assert_eq!(
                reader.next_packet(),
                Err(FrameError {
                    len: len.into(),
                    mtu
                })
            );
        }
        assert_eq!(
            FrameError { len: 19, mtu: 1400 }.to_string(),
            "vpn packet frame length 19 is outside 20..=1400"
        );
    }

    fn ipv4(proto: u8, dst: [u8; 4]) -> Vec<u8> {
        let mut p = vec![0u8; 28];
        p[0] = 0x45;
        p[9] = proto;
        p[12..16].copy_from_slice(&[100, 64, 0, 1]);
        p[16..20].copy_from_slice(&dst);
        p
    }

    fn ipv6(next: u8, dst: Ipv6Addr) -> Vec<u8> {
        let mut p = vec![0u8; 48];
        p[0] = 0x60;
        p[6] = next;
        p[24..40].copy_from_slice(&dst.octets());
        p
    }

    #[test]
    fn inspect_reads_the_destination_and_whether_it_is_icmp() {
        assert_eq!(
            inspect(&ipv4(1, [10, 0, 0, 5])),
            Some(PacketInfo {
                dst: "10.0.0.5".parse().unwrap(),
                icmp: true
            })
        );
        assert_eq!(
            inspect(&ipv4(6, [10, 0, 0, 5])).map(|i| i.icmp),
            Some(false),
            "TCP"
        );
        let dst: Ipv6Addr = "fd00::5".parse().unwrap();
        assert_eq!(
            inspect(&ipv6(58, dst)),
            Some(PacketInfo {
                dst: IpAddr::V6(dst),
                icmp: true
            })
        );
        assert_eq!(inspect(&ipv6(17, dst)).map(|i| i.icmp), Some(false), "UDP");
        assert_eq!(
            inspect(&ipv6(1, dst)).map(|i| i.icmp),
            Some(false),
            "1 is not ICMPv6"
        );
    }

    #[test]
    fn inspect_refuses_what_is_not_an_ip_packet() {
        assert_eq!(inspect(&[]), None);
        assert_eq!(
            inspect(&ipv4(1, [10, 0, 0, 5])[..19]),
            None,
            "short IPv4 header"
        );
        assert_eq!(
            inspect(&ipv6(58, Ipv6Addr::LOCALHOST)[..39]),
            None,
            "short IPv6 header"
        );
        let mut other = ipv4(1, [10, 0, 0, 5]);
        other[0] = 0x55;
        assert_eq!(inspect(&other), None, "version 5");
    }
}
