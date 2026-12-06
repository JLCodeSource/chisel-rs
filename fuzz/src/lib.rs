//! The checks behind each cargo-fuzz target, and their seed corpora (docs/fuzzing.md).
//!
//! Every target is a plain function, so it runs under libFuzzer (`cargo fuzz run <target>`,
//! nightly) and also in `cargo test` on stable, which replays every seed and every saved crash
//! in `regressions/<target>/`. A panic is a finding.

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use chisel_core::config::Config;
use chisel_core::extensions::{Answer, Capability, Offer, Outcome, read_answer};
use chisel_core::remote::decode_remote;
use chisel_tunnel::udp::{Encoder, Packet, read_packet};

/// libFuzzer's entry-point macro, for `fuzz_targets/`.
pub use libfuzzer_sys::fuzz_target;

/// Every target, by its `fuzz_targets/<name>.rs` name.
pub const TARGETS: [&str; 14] = [
    "remote",
    "config",
    "udp_frames",
    "http_head",
    "authfile",
    "go_regex",
    "extensions",
    "vpn_setup",
    "vpn_flow",
    "vpn_packets",
    "vpn_allow",
    "identities",
    "mappings_wire",
    "chain",
];

/// Runs `target` on `data`.
pub fn run(target: &str, data: &[u8]) {
    match target {
        "remote" => remote(data),
        "config" => config(data),
        "udp_frames" => udp_frames(data),
        "http_head" => http_head(data),
        "authfile" => authfile(data),
        "go_regex" => go_regex(data),
        "extensions" => extensions(data),
        "vpn_setup" => vpn_setup(data),
        "vpn_flow" => vpn_flow(data),
        "vpn_packets" => vpn_packets(data),
        "vpn_allow" => vpn_allow(data),
        "identities" => identities(data),
        "mappings_wire" => mappings_wire(data),
        "chain" => chain(data),
        other => panic!("unknown fuzz target {other}"),
    }
}

/// A remote string (`chisel client` arguments, `R:…`, `socks`, `…/udp`): parsing never panics,
/// and a parsed remote's wire form parses again to the same remote, unless Go's cannot either
/// (`go_cannot_round_trip`). A stdio remote's wire form never carries its local host and port
/// (`Local()` is `stdio`), so those are left out of the comparison (`stdio:.0.1:22.1:22` loses
/// `.0.1`, in Go too).
pub fn remote(data: &[u8]) {
    let Ok(s) = std::str::from_utf8(data) else {
        return;
    };
    let _ = chisel_core::remote::l4_proto(s);
    if let Ok(r) = decode_remote(s) {
        let wire = r.encode();
        if go_cannot_round_trip(&r) {
            return;
        }
        let again = decode_remote(&wire)
            .unwrap_or_else(|e| panic!("{s:?} parsed, but its wire form {wire:?} did not: {e:?}"));
        let (again, r) = if r.stdio {
            (without_local(again), without_local(r))
        } else {
            (again, r)
        };
        assert_eq!(again, r, "{s:?} -> {wire:?} changed the remote");
    }
}

/// Remotes whose wire form does not read back as the same remote in Go either (each found by
/// the `remote` target, its input kept in `regressions/remote/`).
fn go_cannot_round_trip(r: &chisel_core::remote::Remote) -> bool {
    // A remote with no remote port that is not SOCKS: Go accepts a bare `stdio`, encodes it as
    // `stdio:127.0.0.1:` and then refuses that (`Missing ports`).
    let no_remote_port = r.remote_port.is_empty() && !r.socks;
    // A local host that is one of the words `DecodeRemote` reads at the start of a remote: the
    // wire form starts with the local host, so a forward remote with local host `R` reads back
    // as reverse (`8080/tcp:R:[::]:25` → `R:8080:[::]:25`), and a non-stdio remote with local
    // host `stdio` reads back as stdio (`::2]stdio:0:socks` → `stdio:2:socks`).
    let keyword_local_host =
        (r.local_host == "R" && !r.reverse) || (r.local_host == "stdio" && !r.stdio);
    // A remote host that ends in a protocol suffix (`/tcp`, `/udp`): the wire form writes the
    // host as a bare token, which `DecodeRemote` reads as host and protocol, so the suffix is
    // dropped (`tcp/3/tcp/tcp::53` → host `tcp/3`) or the remote is refused as cross-protocol
    // (`h/udp/tcp:1`).
    let protocol_remote_host = !chisel_core::remote::l4_proto(&r.remote_host).1.is_empty();
    no_remote_port || keyword_local_host || protocol_remote_host
}

/// `r` without its local host and port, which a stdio remote's wire form does not carry.
fn without_local(r: chisel_core::remote::Remote) -> chisel_core::remote::Remote {
    chisel_core::remote::Remote {
        local_host: String::new(),
        local_port: String::new(),
        ..r
    }
}

/// The `config` request payload a server receives: decoding never panics, and a decoded
/// config survives an encode-decode round trip unchanged.
pub fn config(data: &[u8]) {
    if let Ok(c) = Config::decode(data) {
        let wire = c.encode();
        assert_eq!(
            Config::decode(wire.as_bytes()).as_ref(),
            Ok(&c),
            "round trip through {wire:?}"
        );
    }
}

/// A UDP channel's gob stream (Go's `udpPacket` frames): decoding never panics, and the packets
/// read re-encode to a stream that decodes to the same packets.
pub fn udp_frames(data: &[u8]) {
    let packets = read_all(data);
    let mut encoder = Encoder::new();
    let wire: Vec<u8> = packets
        .iter()
        .flat_map(|p| encoder.encode(&p.src, &p.payload))
        .collect();
    assert_eq!(read_all(&wire), packets, "re-encoded stream");
}

/// Every packet up to the end of `data`, or up to the first error.
fn read_all(mut data: &[u8]) -> Vec<Packet> {
    let mut packets = Vec::new();
    while let Ok(Some(p)) = ready(read_packet(&mut data)) {
        packets.push(p);
    }
    packets
}

/// The server's HTTP request head reader (PR 105) and parser. The first byte picks how many
/// bytes the connection hands out per read; the rest is what the client sent. The head must end
/// at the first blank line, and every byte after it must reach the WebSocket layer unchanged.
pub fn http_head(data: &[u8]) {
    let Some((&chunk, sent)) = data.split_first() else {
        return;
    };
    let Ok((len, rest)) = ready(chisel_server::fuzzing::read_head(sent, usize::from(chunk))) else {
        return;
    };
    assert!(len <= chisel_tunnel::MAX_HEAD, "head of {len} bytes");
    let blank = sent
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("a head was read without a blank line");
    assert_eq!(
        len,
        blank + 4,
        "the head did not end at the first blank line"
    );
    assert_eq!(rest, &sent[len..], "bytes after the head");
}

/// An `--authfile` (and `--auth user:pass`): parsing never panics, and checking an address
/// against every parsed user never panics.
pub fn authfile(data: &[u8]) {
    let Ok(s) = std::str::from_utf8(data) else {
        return;
    };
    let _ = chisel_core::users::parse_auth(s);
    if let Ok(users) = chisel_core::users::parse_authfile(s) {
        for user in &users {
            for addr in ["127.0.0.1:80", "R:0.0.0.0:2222", "socks", ""] {
                let _ = user.has_access(addr);
            }
        }
    }
}

/// An authfile address pattern in Go's regexp syntax: translating never panics, and compiling
/// the translation never panics (it may fail, which the authfile reports).
pub fn go_regex(data: &[u8]) {
    let Ok(s) = std::str::from_utf8(data) else {
        return;
    };
    if let Some(translated) = chisel_core::fuzzing::go_regex_translate(s) {
        let _ = regex::Regex::new(&translated);
    }
}

/// Polls `fut` once: the readers here are in-memory and never wait.
fn ready<T>(fut: impl Future<Output = T>) -> T {
    match pin!(fut).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => v,
        Poll::Pending => panic!("an in-memory read did not complete at once"),
    }
}

// ---- The v0.3 wire formats (crs-wwxa.6): extensions, the VPN, mappings, identities, chains. ----

/// What chisel-rs itself implements, as a peer's negotiation sees it.
const CAPABILITIES: [Capability; 3] = [
    chisel_core::identities::CAPABILITY,
    chisel_core::mappings::wire::CAPABILITY,
    chisel_core::vpn::CAPABILITY,
];

/// `data` through serde and back: the same value.
fn serde_round_trip<T>(value: &T)
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let wire = serde_json::to_vec(value).expect("serialises");
    let again: T = serde_json::from_slice(&wire)
        .unwrap_or_else(|e| panic!("{value:?} serialised to {wire:?}, which did not read: {e}"));
    assert_eq!(&again, value, "round trip through {wire:?}");
}

/// The `ChiselRsExtensions` envelope (decision 0005): reading an offer or an answer from any
/// bytes never panics; an offer survives serde; the server's answer to it accepts only what both
/// sides implement, and nothing with wire names without a domain; and the client reads that
/// answer back as exactly what was agreed.
pub fn extensions(data: &[u8]) {
    if let Some(offer) = Offer::from_config(data) {
        serde_round_trip(&offer);
        for domain in [None, Some("example.org")] {
            let answer = Answer::select(&offer, &CAPABILITIES, domain);
            for (name, version) in &answer.accept {
                let capability = CAPABILITIES
                    .iter()
                    .find(|c| c.name == name)
                    .unwrap_or_else(|| panic!("{name} accepted, but not implemented"));
                assert!(capability.versions.contains(version), "{name}/{version}");
                assert!(
                    offer.offer[name].contains(version),
                    "{name}/{version} not offered"
                );
                assert!(
                    domain.is_some() || !capability.wire_names,
                    "{name} accepted without a domain"
                );
            }
            match read_answer(&answer.encode(), &offer, &CAPABILITIES, domain) {
                Outcome::Agreed(agreed) => assert_eq!(agreed, answer.agreed()),
                other => panic!("the server's own answer read as {other:?}"),
            }
        }
    }
    let offer = Offer::of(&CAPABILITIES);
    for pinned in [None, Some("example.org")] {
        let _ = read_answer(data, &offer, &CAPABILITIES, pinned);
    }
    if let Ok(s) = std::str::from_utf8(data) {
        let _ = chisel_core::extensions::validate_domain(s);
    }
}

/// The `vpn-setup@D` request and reply (0007 §2.1): reading never panics and survives serde; the
/// MTU granted for any request is within `MIN_MTU..=DEFAULT_MTU`; the routes granted under a
/// policy are each covered by it, sorted and without duplicates.
pub fn vpn_setup(data: &[u8]) {
    use chisel_core::prefix::Prefix;
    use chisel_core::vpn::{self, SetupReply, SetupRequest};
    if let Ok(request) = serde_json::from_slice::<SetupRequest>(data) {
        serde_round_trip(&request);
        let mtu = vpn::granted_mtu(request.mtu);
        assert!(
            (vpn::MIN_MTU..=vpn::DEFAULT_MTU).contains(&mtu),
            "mtu {mtu}"
        );
        let allow: Vec<Prefix> = ["10.0.0.0/8", "192.168.1.0/24", "fd00::/8", "127.0.0.0/8"]
            .iter()
            .map(|p| p.parse().expect("a prefix"))
            .collect();
        let routes = vpn::grant(&request.routes, &allow);
        for route in &routes {
            assert!(
                allow.iter().any(|a| a.covers(route)),
                "{route} outside the policy"
            );
        }
        assert!(
            routes.windows(2).all(|w| w[0] < w[1]),
            "{routes:?} not sorted and unique"
        );
    }
    if let Ok(reply) = serde_json::from_slice::<SetupReply>(data) {
        serde_round_trip(&reply);
    }
}

/// The extra data of a `vpn-tcp@D` or `vpn-udp@D` open (0007 §2.3): reading never panics and
/// survives serde, and a policy with the broadest entries never lets a flow to an internal
/// address through.
pub fn vpn_flow(data: &[u8]) {
    use chisel_core::mappings::Proto;
    use chisel_core::vpn::{FlowOpen, VpnPolicy};
    if let Ok(open) = serde_json::from_slice::<FlowOpen>(data) {
        serde_round_trip(&open);
        let broad = VpnPolicy {
            allow: vec![
                "0.0.0.0/0".parse().expect("entry"),
                "::/0".parse().expect("entry"),
            ],
            ..VpnPolicy::default()
        };
        for proto in [Proto::Tcp, Proto::Udp] {
            if broad.allows_flow(open.dst, proto) {
                assert!(
                    !chisel_core::prefix::internal(open.dst.ip()),
                    "a broad entry let a flow reach {}",
                    open.dst
                );
            }
        }
    }
}

/// The packet channel's frames and a `vpn-udp@D` channel's datagrams (0007 §2.2, §2.3). Byte 0 is
/// how many bytes arrive per read, bytes 1-2 the MTU, the rest the stream. Reading never panics,
/// however the stream is cut into reads: the packets it yields are the same cut any other way,
/// each within `20..=MTU`, and encode back to a stream that reads as the same packets. Whatever
/// is inspected is inspected without panic, and an echo request survives its own encoding.
pub fn vpn_packets(data: &[u8]) {
    use chisel_core::vpn::{self, DatagramReader, FrameReader};
    let [chunk, hi, lo, stream @ ..] = data else {
        return;
    };
    let (chunk, mtu) = (
        usize::from(*chunk).max(1),
        usize::from(u16::from_be_bytes([*hi, *lo])),
    );
    let read = |chunk: usize| {
        let mut reader = FrameReader::new(mtu);
        let mut packets = Vec::new();
        'stream: for part in stream.chunks(chunk) {
            reader.push(part);
            loop {
                match reader.next_packet() {
                    Ok(Some(packet)) => packets.push(packet),
                    Ok(None) => break,
                    Err(_) => break 'stream,
                }
            }
        }
        packets
    };
    let packets = read(chunk);
    assert_eq!(
        packets,
        read(stream.len().max(1)),
        "the cut changed the packets"
    );
    let mut encoded = Vec::new();
    for packet in &packets {
        assert!(
            (vpn::MIN_PACKET..=mtu).contains(&packet.len()),
            "{} bytes",
            packet.len()
        );
        let _ = vpn::inspect(packet);
        if let Some(echo) = chisel_core::vpn::icmp::echo_request(packet) {
            let again = chisel_core::vpn::icmp::request_packet(&echo);
            assert_eq!(
                chisel_core::vpn::icmp::echo_request(&again).as_ref(),
                Some(&echo),
                "an echo request did not survive its own encoding"
            );
        }
        vpn::encode_frame(packet, &mut encoded);
    }
    let mut again = FrameReader::new(mtu);
    again.push(&encoded);
    for packet in &packets {
        assert_eq!(
            again.next_packet().ok().flatten().as_ref(),
            Some(packet),
            "re-encoded stream"
        );
    }
    let datagrams = |chunk: usize| {
        let mut reader = DatagramReader::new(mtu);
        let mut seen = Vec::new();
        for part in stream.chunks(chunk) {
            reader.push(part);
            while let Some(datagram) = reader.next_datagram() {
                seen.push(datagram);
            }
        }
        seen
    };
    // Oversized datagrams are skipped as they arrive, so their count may differ by the cut, but
    // the whole datagrams may not.
    let whole = |seen: Vec<vpn::Datagram>| {
        seen.into_iter()
            .filter(|d| matches!(d, vpn::Datagram::Data(_)))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        whole(datagrams(chunk)),
        whole(datagrams(stream.len().max(1)))
    );
}

/// The internal blocks, by their own spelling rather than `Prefix::reaches`' table: the
/// shortest prefix length with which an entry may reach `ip` (0007 §7, 0011 §3), or `None` when
/// `ip` is not internal. A broad entry (`0.0.0.0/0`) never reaches cloud metadata; only one lying
/// wholly within the block does. IPv4-mapped addresses count as their IPv4 form.
fn internal_min_len(prefix_is_v4: bool, ip: std::net::IpAddr) -> Option<u8> {
    use std::net::IpAddr;
    let v4_len = |a: std::net::Ipv4Addr| -> Option<u8> {
        if a.is_loopback() {
            Some(8)
        } else if a.octets()[..2] == [169, 254] {
            Some(16)
        } else if a.is_unspecified() {
            Some(32)
        } else {
            None
        }
    };
    match ip {
        IpAddr::V4(a) => v4_len(a),
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(mapped) => v4_len(mapped).map(|n| if prefix_is_v4 { n } else { 96 + n }),
            None if a.is_loopback() || a.is_unspecified() => Some(128),
            None if a.segments()[0] & 0xffc0 == 0xfe80 => Some(10),
            None => None,
        },
    }
}

/// Addresses a policy is asked about: the internal ones, and some that are not.
const PROBES: [&str; 12] = [
    "127.0.0.1",
    "127.255.255.254",
    "169.254.169.254",
    "0.0.0.0",
    "10.1.2.3",
    "::1",
    "fe80::1",
    "::",
    "::ffff:127.0.0.1",
    "::ffff:169.254.169.254",
    "fd00::5",
    "8.8.8.8",
];

/// A VPN policy never lets an internal address through a broad entry, whether for a flow
/// (`allows_flow`) or for a packet, echo or resolver (`allows`, which a limited entry never
/// opens at all).
fn check_vpn_policy(policy: &chisel_core::vpn::VpnPolicy) {
    use chisel_core::mappings::Proto;
    for probe in PROBES {
        let ip: std::net::IpAddr = probe.parse().expect("a probe");
        let covering = |unlimited_only: bool| {
            policy.allow.iter().any(|e| {
                let limited = e.to_string() != e.prefix.to_string();
                !(unlimited_only && limited)
                    && e.prefix.contains(ip)
                    && internal_min_len(e.prefix.addr().is_ipv4(), ip)
                        .is_none_or(|n| e.prefix.len() >= n)
            })
        };
        assert!(
            !policy.allows(ip) || covering(true),
            "allows({ip}): no entry reaches it"
        );
        for port in [22, 53, 443, 65535] {
            for proto in [Proto::Tcp, Proto::Udp] {
                let dst = std::net::SocketAddr::new(ip, port);
                assert!(
                    !policy.allows_flow(dst, proto) || covering(false),
                    "allows_flow({dst}, {proto:?}): no entry reaches it"
                );
            }
        }
    }
}

/// A `vpn.allow` entry (0007 §7), `10.1.2.3/32:443/tcp`: parsing never panics; a parsed entry
/// prints and parses back to itself; and, alone in a policy, it keeps the internal-address rule.
pub fn vpn_allow(data: &[u8]) {
    use chisel_core::vpn::{AllowEntry, VpnPolicy};
    let Ok(s) = std::str::from_utf8(data) else {
        return;
    };
    let _ = chisel_core::prefix::Prefix::parse(s);
    if let Ok(entry) = s.parse::<AllowEntry>() {
        let printed = entry.to_string();
        assert_eq!(
            printed.parse::<AllowEntry>().as_ref(),
            Ok(&entry),
            "{s:?} -> {printed:?}"
        );
        check_vpn_policy(&VpnPolicy {
            allow: vec![entry],
            ..VpnPolicy::default()
        });
    }
}

/// An `--identities` file (decision 0006 §2): parsing never panics, including its `mappings`
/// and `vpn` entries; every identity it yields has a name without `:`, at least one key, and
/// keys no other identity has; every resolver of its VPN policy is within it; and the policy
/// keeps the internal-address rule.
pub fn identities(data: &[u8]) {
    use chisel_core::identities::parse_identities;
    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(data) {
        let _ = chisel_core::mappings::parse_policy(&value);
    }
    let Ok(s) = std::str::from_utf8(data) else {
        return;
    };
    let Ok(identities) = parse_identities(s) else {
        return;
    };
    let mut fingerprints = std::collections::BTreeSet::new();
    for identity in &identities {
        assert!(
            !identity.name.is_empty() && !identity.name.contains(':'),
            "{:?}",
            identity.name
        );
        assert!(!identity.keys.is_empty(), "{} has no keys", identity.name);
        for key in &identity.keys {
            assert!(
                fingerprints.insert(key.fingerprint.clone()),
                "{} twice",
                key.fingerprint
            );
        }
        for addr in ["127.0.0.1:80", "R:0.0.0.0:2222", "socks", ""] {
            let _ = identity.has_access(addr);
        }
        if let Some(vpn) = &identity.vpn {
            for resolver in &vpn.dns {
                assert!(
                    vpn.allows(*resolver),
                    "{}: resolver {resolver} outside allow",
                    identity.name
                );
            }
            check_vpn_policy(vpn);
        }
    }
}

/// The requests and the channel open of dynamic mappings (decision 0011 §4): reading any of them
/// never panics and survives serde, and a mapping id that validates is 1 to 64 safe bytes.
pub fn mappings_wire(data: &[u8]) {
    use chisel_core::mappings::wire::{
        AddReply, AddRequest, ConnOpen, ListReply, ListRequest, RemoveReply, RemoveRequest,
        parse_request, validate_id,
    };
    if let Ok(add) = parse_request::<AddRequest>(data) {
        serde_round_trip(&add);
        let _ = decode_remote(&add.remote);
        let _ = validate_id(&add.id);
    }
    if let Ok(remove) = parse_request::<RemoveRequest>(data) {
        serde_round_trip(&remove);
        if let Some(drain) = &remove.drain {
            let _ = chisel_core::duration::parse_duration(drain);
        }
    }
    if let Ok(list) = parse_request::<ListRequest>(data) {
        serde_round_trip(&list);
    }
    if let Ok(open) = parse_request::<ConnOpen>(data) {
        serde_round_trip(&open);
    }
    let _ = serde_json::from_slice::<AddReply>(data).map(|r| serde_round_trip(&r));
    let _ = serde_json::from_slice::<RemoveReply>(data).map(|r| serde_round_trip(&r));
    let _ = serde_json::from_slice::<ListReply>(data).map(|r| serde_round_trip(&r));
    if let Ok(id) = std::str::from_utf8(data)
        && validate_id(id).is_ok()
    {
        assert!((1..=64).contains(&id.len()), "id of {} bytes", id.len());
        assert!(
            id.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        );
    }
}

/// A `--chain @file` (decision 0012 §1): reading never panics; a chain it accepts has 1 to 16
/// hops, each with a server.
pub fn chain(data: &[u8]) {
    let Ok(s) = std::str::from_utf8(data) else {
        return;
    };
    let env = |name: &str| (name == "HOP_AUTH").then(|| "user:pass".to_owned());
    if let Ok(hops) = chain_cmd::file_hops(s, &env) {
        assert!((1..=16).contains(&hops.len()), "{} hops", hops.len());
    }
}

#[allow(dead_code)]
#[path = "../../crates/cli/src/cmd/chain.rs"]
mod chain_cmd;
/// The CLI's chain-file reader and the header parsing it uses, compiled in from the binary's
/// source (the binary has no library to link), so fuzzing them changes none of the shipped crates.
#[allow(dead_code)]
#[path = "../../crates/cli/src/cmd/headers.rs"]
mod headers;

const REMOTES: &str = include_str!("../../fixtures/remotes.json");
const CONFIG: &str = include_str!("../../fixtures/config.json");
const UDP: &str = include_str!("../../fixtures/udp.json");
const USERS: &str = include_str!("../../fixtures/users.json");

/// The seed corpus of `target`, from `fixtures/` (Go's golden data) where it has some.
pub fn seeds(target: &str) -> Vec<Vec<u8>> {
    let json = |s: &str| -> serde_json::Value { serde_json::from_str(s).expect("fixture JSON") };
    let strings = |v: &serde_json::Value, list: &str, field: &str| -> Vec<Vec<u8>> {
        v[list]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c[field].as_str())
            .map(|s| s.as_bytes().to_vec())
            .collect()
    };
    match target {
        "remote" => {
            let v = json(REMOTES);
            let mut seeds = strings(&v, "remotes", "input");
            seeds.extend(strings(&v, "l4proto", "input"));
            seeds
        }
        "config" => strings(&json(CONFIG), "cases", "json"),
        "udp_frames" => {
            let v = json(UDP);
            let streams = v["streams"].as_array().into_iter().flatten();
            let mut seeds = Vec::new();
            for stream in streams {
                seeds.extend(stream["stream_hex"].as_str().map(hex));
                let packets = stream["packets"].as_array().into_iter().flatten();
                seeds.extend(packets.filter_map(|p| p["frame_hex"].as_str()).map(hex));
            }
            seeds
        }
        "http_head" => HEADS
            .iter()
            .flat_map(|head| [1u8, 7, 255].map(|chunk| [&[chunk], *head].concat()))
            .collect(),
        "authfile" => {
            let v = json(USERS);
            let mut seeds = strings(&v, "authfiles", "file");
            seeds.extend(strings(&v, "parse_auth", "input"));
            seeds
        }
        "go_regex" => {
            let v = json(USERS);
            let files = v["authfiles"].as_array().into_iter().flatten();
            files
                .filter_map(|f| f["file"].as_str())
                .filter_map(|f| serde_json::from_str::<serde_json::Value>(f).ok())
                .filter_map(|f| f.as_object().cloned())
                .flat_map(|users| users.into_values())
                .filter_map(|patterns| patterns.as_array().cloned())
                .flatten()
                .filter_map(|p| p.as_str().map(|s| s.as_bytes().to_vec()))
                .collect()
        }
        "extensions" => vec![
            br#"{"ChiselRsExtensions":{"V":1,"Offer":{"identity":[1],"mappings":[1],"vpn":[1]}}}"#.to_vec(),
            br#"{"ChiselRsExtensions":{"V":1,"Accept":{"identity":1,"vpn":1},"Data":{"identity":{"Name":"alice","Key":"SHA256:x"}},"Domain":"example.org"}}"#.to_vec(),
            br#"{"ChiselRsExtensions":{"V":1,"Accept":{}}}"#.to_vec(),
            br#"{"ChiselRsExtensions":{"V":1,"Offer":{"vpn":[1,2],"future":[7]}}}"#.to_vec(),
        ],
        "vpn_setup" => vec![
            br#"{"Routes":["10.0.0.0/8","fd00::/8"],"Mtu":1500}"#.to_vec(),
            br#"{"Routes":[],"Mtu":0}"#.to_vec(),
            br#"{"Address4":"100.64.3.7/32","Address6":"fd7a::7/128","Routes":["10.0.0.0/8"],"Mtu":1400,"Dns":["10.0.0.53"]}"#.to_vec(),
        ],
        "vpn_flow" => vec![
            br#"{"Dst":"10.0.0.5:443","Src":"100.64.3.7:51123"}"#.to_vec(),
            br#"{"Dst":"[fd00::5]:53"}"#.to_vec(),
            br#"{"Dst":"127.0.0.1:22"}"#.to_vec(),
            br#"{"Dst":"[::ffff:169.254.169.254]:80"}"#.to_vec(),
        ],
        "vpn_packets" => {
            let ping = chisel_core::vpn::icmp::request_packet(&chisel_core::vpn::icmp::Echo {
                src: "100.64.3.7".parse().expect("ip"),
                dst: "10.0.0.5".parse().expect("ip"),
                id: 0x0bee,
                seq: 1,
                data: vec![7; 32],
            });
            let mut stream = Vec::new();
            chisel_core::vpn::encode_frame(&ping, &mut stream);
            chisel_core::vpn::encode_frame(&ping, &mut stream);
            let mut datagrams = Vec::new();
            chisel_core::vpn::encode_datagram(b"hello", &mut datagrams);
            let with = |chunk: u8, mtu: u16, body: &[u8]| {
                [&[chunk][..], &mtu.to_be_bytes(), body].concat()
            };
            vec![
                with(255, 1400, &stream),
                with(3, 1400, &stream),
                with(1, 1400, &datagrams),
                with(255, 1400, &[0, 0, 0, 19, 1, 2, 3]),
                with(255, 1400, &[0, 0, 5, 121]),
            ]
        }
        "vpn_allow" => [
            "10.0.0.0/8",
            "10.1.2.3",
            "10.1.2.3/32:443/tcp",
            "10.0.0.0/8:22,8000-8099",
            "fd00::5/128:53/udp",
            "0.0.0.0/0",
            "::/0",
            "127.0.0.0/8:22",
            "169.254.169.254/32",
        ]
        .iter()
        .map(|s| s.as_bytes().to_vec())
        .collect(),
        "identities" => vec![
            format!(
                r#"{{"alice":{{"keys":["{KEY}"],"remotes":["*"],"vpn":{{"allow":["10.0.0.0/8","127.0.0.1/32:22/tcp"],"dns":["10.0.0.53"]}},"mappings":{{"forward":["8000-8099"]}}}}}}"#
            )
            .into_bytes(),
            format!(r#"{{"bob":{{"keys":["{KEY}"]}}}}"#).into_bytes(),
            br#"{}"#.to_vec(),
        ],
        "mappings_wire" => vec![
            br#"{"Id":"web","Remote":"R:8080:127.0.0.1:80","Replace":true}"#.to_vec(),
            br#"{"Id":"web","Drain":"5s"}"#.to_vec(),
            br#"{}"#.to_vec(),
            br#"{"Id":"web"}"#.to_vec(),
            br#"{"Id":"web","Bound":"0.0.0.0:8080"}"#.to_vec(),
            br#"{"Mappings":[{"Id":"web","Remote":"R:8080:127.0.0.1:80","Conns":0,"Since":"2026-12-06T00:00:00Z"}]}"#.to_vec(),
            b"web-1.a_b".to_vec(),
        ],
        "chain" => vec![
            br#"{"hops":[{"server":"https://a.example:443","fingerprint":"SHA256:x","auth_env":"HOP_AUTH","headers":["X-A: 1"],"tls":{"skip_verify":true,"sni":"a.example"},"keepalive":"30s"},{"server":"b.example:8080","auth":"u:p","hostname":"b"}]}"#.to_vec(),
            br#"{"hops":[]}"#.to_vec(),
            br#"{"hops":[{"server":"x","auth":"a:b","auth_env":"HOP_AUTH"}]}"#.to_vec(),
        ],
        other => panic!("unknown fuzz target {other}"),
    }
}

/// A public key line for the identities seeds (a throwaway; its private half was discarded).
const KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHOGhDutgWB7f0nmN+fBE48wnmiE4BXPnTi5lkdKZ/I6 fuzz-seed";

/// Request heads a chisel server sees, each followed by the first bytes of what comes next.
const HEADS: [&[u8]; 4] = [
    b"GET / HTTP/1.1\r\nHost: example.com\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
      Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\
      Sec-WebSocket-Protocol: chisel-v3\r\n\r\n\x82\x05hello",
    b"GET /health HTTP/1.1\r\nHost: x\r\n\r\n",
    b"POST /version HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\n\r\nbody",
    b"GET / HTTP/1.1\r\nUpgrade: websocket\r\nSec-WebSocket-Protocol: other\r\n\r\n",
];

fn hex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).expect("hex fixture"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Every target accepts its seeds, and every crash saved under `regressions/<target>/`
    /// (each a bug fixed with its own test) stays fixed.
    #[test]
    fn seeds_and_regressions_pass_every_target() {
        let regressions = Path::new(env!("CARGO_MANIFEST_DIR")).join("regressions");
        for target in TARGETS {
            let seeds = seeds(target);
            assert!(!seeds.is_empty(), "{target} has no seeds");
            for seed in &seeds {
                run(target, seed);
            }
            if let Ok(saved) = std::fs::read_dir(regressions.join(target)) {
                for file in saved {
                    run(target, &std::fs::read(file.unwrap().path()).unwrap());
                }
            }
        }
    }

    /// The properties are not vacuous: a few cases with known outcomes.
    #[test]
    fn the_properties_see_real_input() {
        assert!(!read_all(&seeds("udp_frames")[0]).is_empty());
        let (len, rest) =
            ready(chisel_server::fuzzing::read_head(HEADS[0], 3)).expect("the upgrade head");
        assert_eq!(&HEADS[0][len..], b"\x82\x05hello");
        assert_eq!(rest, b"\x82\x05hello");
    }
}
