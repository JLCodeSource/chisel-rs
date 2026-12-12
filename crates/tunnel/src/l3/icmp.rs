//! The ICMP errors a node writes itself (decision 0019 §7): ICMPv6 "packet too big" for a
//! packet over its lane's budget, so the kernel that sent it lowers its path MTU. The error
//! is generated at the TUN, so nothing on the way can filter it.

use std::net::{IpAddr, Ipv6Addr};
use std::time::{Duration, Instant};

use chisel_core::vpn::icmp::icmpv6_packet;

use super::MIN_MTU;
use super::header::parse;
use crate::quic_flows::{Lane, Sent};

const HEADER: usize = 40;
const PACKET_TOO_BIG: u8 = 2;
/// ICMPv6 types below this are errors.
const FIRST_INFORMATIONAL: u8 = 128;

/// The "packet too big" answering `packet`, which is over `mtu`: from its destination to its
/// source, quoting as much of it as 1280 bytes hold. `None` when there is to be no answer:
/// `mtu` is under 1280, which a host ignores (RFC 8201 §4), or (RFC 4443 §2.4) it is not a
/// valid IPv6 packet, it is itself an ICMPv6 error, or its source or destination is not one
/// host. IPv4 is slice L4's.
pub fn too_big(packet: &[u8], mtu: u32) -> Option<Vec<u8>> {
    if (mtu as usize) < MIN_MTU {
        return None;
    }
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

/// How many ICMPv6 errors a node may write (RFC 4443 §2.4(f)): a token bucket, so a source of
/// oversize packets cannot draw an error for each.
#[derive(Debug)]
pub struct ErrorLimit {
    /// When the bucket is full again: each error written puts it one interval further off.
    full_at: Instant,
}

impl ErrorLimit {
    /// The most errors at once.
    pub const BURST: u32 = 32;
    /// The errors a second that follow.
    pub const PER_SECOND: u32 = 100;

    /// A full bucket at `now`.
    pub fn new(now: Instant) -> ErrorLimit {
        ErrorLimit { full_at: now }
    }

    /// Whether an error may be written at `now`; it is then counted as written.
    pub fn allow(&mut self, now: Instant) -> bool {
        let interval = Duration::from_secs(1) / Self::PER_SECOND;
        let full_at = self.full_at.max(now);
        let allowed = full_at - now <= interval * (Self::BURST - 1);
        if allowed {
            self.full_at = full_at + interval;
        }
        allowed
    }
}

/// Sends `packet` on `lane`; one over the lane's budget is not sent, and its "packet too big"
/// comes back for the device it came from, when `allow` lets one more error be written.
pub fn send_or_answer(
    lane: &Lane,
    packet: &[u8],
    allow: impl FnOnce() -> bool,
) -> (Sent, Option<Vec<u8>>) {
    let sent = lane.send(packet);
    let answer = (sent == Sent::TooBig)
        .then(|| u32::try_from(lane.max_packet()?).ok())
        .flatten()
        .and_then(|mtu| too_big(packet, mtu))
        .filter(|_| allow());
    (sent, answer)
}

/// Notices, once a lane, that its path has shrunk so far that it no longer carries IPv6's
/// minimum MTU: what is over its budget can then only be dropped, with no answer.
#[derive(Debug, Default)]
pub struct Narrowing(bool);

impl Narrowing {
    /// What to log, the first time `sent` says so of `lane`.
    pub fn notice(&mut self, lane: &Lane, sent: Sent) -> Option<&'static str> {
        let narrow = sent == Sent::TooBig && lane.max_packet().is_some_and(|max| max < MIN_MTU);
        let first = narrow && !std::mem::replace(&mut self.0, true);
        first.then_some("L3 path too small for IPv6 now: packets over its datagrams are dropped")
    }
}
