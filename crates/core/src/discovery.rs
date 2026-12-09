//! The discovery relay's checks (decision 0013 §16): which mDNS and SSDP datagrams of an
//! offered LAN may cross the offer. Pure functions over bytes, with no sockets, so the
//! client's relay and its tests share them. chisel-rs only; nothing here touches the wire.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

use crate::prefix::Prefix;

/// The largest datagram relayed: no fragments (0013 §16.4).
pub const MAX_DATAGRAM: usize = 1472;

/// The service types relayed when an offer asks for discovery and names none (0013 §16.3).
pub const BUILT_IN: &[&str] = &[];

/// Which protocol a datagram belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Mdns,
    Ssdp,
}

/// Why a datagram was not relayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drop {
    TooBig,
    Malformed,
    /// An answer where a query is expected, or the reverse.
    WrongDirection,
    /// Names no service type at all.
    NoService,
    /// Names a service type that is not on the allowlist.
    NotAllowed,
    /// Carries an address outside the offer.
    OutsideOffer,
    /// The source address is outside the offer.
    SourceOutsideOffer,
    RateLimited,
    Duplicate,
}

/// An allowlist of service types: mDNS names such as `_ipp._tcp`, SSDP `ST`/`NT` values, or `*`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Services(Vec<String>);

impl Services {
    /// The allowlist `list`; an empty list is the built-in one.
    pub fn new(_list: &[String]) -> Services {
        todo!()
    }

    /// Whether the mDNS name `name` is a listed service type, or an instance of one.
    pub fn allows_mdns(&self, _name: &str) -> bool {
        todo!()
    }

    /// Whether the SSDP type `st` (an `ST` or `NT` value) is listed.
    pub fn allows_ssdp(&self, _st: &str) -> bool {
        todo!()
    }
}

/// A multicast DNS answer from the LAN: the service types it carries, when every service it
/// names is allowed and every address it holds lies inside `net` (0013 §16.1, §16.4).
pub fn mdns_answer(_packet: &[u8], _net: &Prefix, _services: &Services) -> Result<Vec<String>, Drop> {
    todo!()
}

/// A multicast DNS query from a VPN client: the service types it asks for, when each is allowed.
pub fn mdns_query(_packet: &[u8], _services: &Services) -> Result<Vec<String>, Drop> {
    todo!()
}

/// An SSDP `NOTIFY` or search response from the LAN: its `NT` or `ST`, when it is allowed and
/// its `LOCATION` is an address inside `net`.
pub fn ssdp_answer(_packet: &[u8], _net: &Prefix, _services: &Services) -> Result<String, Drop> {
    todo!()
}

/// An SSDP `M-SEARCH` from a VPN client: its `ST`, when it is allowed (`ssdp:all` always is).
pub fn ssdp_query(_packet: &[u8], _services: &Services) -> Result<String, Drop> {
    todo!()
}

/// A token bucket.
#[derive(Debug, Clone)]
pub struct Bucket {
    _private: (),
}

impl Bucket {
    pub fn new(_per_second: u32, _burst: u32, _now: Instant) -> Bucket {
        todo!()
    }

    pub fn take(&mut self, _now: Instant) -> bool {
        todo!()
    }
}

/// The rate, source and duplicate checks of one offer and kind (0013 §16.4 steps 2, 5 and 6).
#[derive(Debug)]
pub struct Gate {
    _sources: HashMap<IpAddr, Bucket>,
    _seen: Vec<(u64, Instant)>,
}

impl Gate {
    pub fn new(_net: Prefix, _own: Vec<IpAddr>, _now: Instant) -> Gate {
        todo!()
    }

    /// Whether the datagram from `src` may be relayed at `now`.
    pub fn admit(&mut self, _src: IpAddr, _packet: &[u8], _now: Instant) -> Result<(), Drop> {
        todo!()
    }
}

#[allow(dead_code)]
const DUPLICATE_WINDOW: Duration = Duration::from_secs(2);

#[cfg(test)]
mod tests {
    use super::*;

    fn net() -> Prefix {
        Prefix::parse("192.168.1.0/24").unwrap()
    }

    fn services(list: &[&str]) -> Services {
        Services::new(&list.iter().map(ToString::to_string).collect::<Vec<_>>())
    }

    /// A DNS message with the given questions and records `(name, type, rdata)`.
    fn dns(response: bool, questions: &[&str], records: &[(&str, u16, Vec<u8>)]) -> Vec<u8> {
        let mut out = vec![0, 0, if response { 0x84 } else { 0 }, 0];
        out.extend((questions.len() as u16).to_be_bytes());
        out.extend((records.len() as u16).to_be_bytes());
        out.extend([0, 0, 0, 0]);
        for q in questions {
            out.extend(name(q));
            out.extend([0, 12, 0, 1]);
        }
        for (n, typ, rdata) in records {
            out.extend(name(n));
            out.extend(typ.to_be_bytes());
            out.extend([0x80, 1, 0, 0, 0, 120]);
            out.extend((rdata.len() as u16).to_be_bytes());
            out.extend(rdata);
        }
        out
    }

    fn name(n: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for label in n.split('.') {
            out.push(label.len() as u8);
            out.extend(label.as_bytes());
        }
        out.push(0);
        out
    }

    fn a(ip: &str) -> (&'static str, u16, Vec<u8>) {
        let ip: std::net::Ipv4Addr = ip.parse().unwrap();
        ("printer.local", 1, ip.octets().to_vec())
    }

    fn ptr(service: &str, instance: &str) -> (String, u16, Vec<u8>) {
        (service.into(), 12, name(instance))
    }

    fn answer(records: Vec<(String, u16, Vec<u8>)>) -> Vec<u8> {
        let records: Vec<(&str, u16, Vec<u8>)> =
            records.iter().map(|(n, t, d)| (n.as_str(), *t, d.clone())).collect();
        dns(true, &[], &records)
    }

    #[test]
    fn nothing_is_allowed_by_an_empty_list_except_the_built_in_types() {
        let s = services(&[]);
        assert!(s.allows_mdns("_ipp._tcp.local"));
        assert!(s.allows_mdns("_googlecast._tcp.local"));
        assert!(!s.allows_mdns("_smb._tcp.local"));
        assert!(!s.allows_mdns("_ssh._tcp.local"));
        assert!(s.allows_ssdp("upnp:rootdevice"));
        assert!(!s.allows_ssdp("urn:schemas-upnp-org:device:InternetGatewayDevice:1"));
    }

    #[test]
    fn a_listed_type_matches_its_instances_and_ignores_case() {
        let s = services(&["_airplay._tcp"]);
        assert!(s.allows_mdns("_airplay._tcp.local"));
        assert!(s.allows_mdns("Living Room._AirPlay._tcp.local"));
        assert!(!s.allows_mdns("x_airplay._tcp.local"));
        assert!(!s.allows_mdns("_ipp._tcp.local"));
    }

    #[test]
    fn a_star_allows_everything_and_only_when_written() {
        let s = services(&["*"]);
        assert!(s.allows_mdns("_smb._tcp.local"));
        assert!(s.allows_ssdp("urn:anything:1"));
    }

    #[test]
    fn an_answer_for_an_allowed_service_inside_the_offer_is_relayed() {
        let (n, t, d) = a("192.168.1.20");
        let mut recs = vec![ptr("_ipp._tcp.local", "Office._ipp._tcp.local")];
        recs.push((n.into(), t, d));
        let got = mdns_answer(&answer(recs), &net(), &services(&[]));
        assert_eq!(got, Ok(vec!["_ipp._tcp.local".to_string()]));
    }

    #[test]
    fn an_answer_with_an_address_outside_the_offer_is_dropped() {
        let (n, t, d) = a("10.0.0.5");
        let recs = vec![ptr("_ipp._tcp.local", "Office._ipp._tcp.local"), (n.into(), t, d)];
        assert_eq!(
            mdns_answer(&answer(recs), &net(), &services(&[])),
            Err(Drop::OutsideOffer)
        );
    }

    #[test]
    fn a_link_local_ipv6_address_is_never_reachable_through_an_offer() {
        let ll: std::net::Ipv6Addr = "fe80::1".parse().unwrap();
        let recs = vec![
            ptr("_ipp._tcp.local", "Office._ipp._tcp.local"),
            ("printer.local".into(), 28, ll.octets().to_vec()),
        ];
        assert_eq!(
            mdns_answer(&answer(recs), &net(), &services(&[])),
            Err(Drop::OutsideOffer)
        );
    }

    #[test]
    fn an_answer_that_also_names_a_forbidden_service_is_dropped_whole() {
        let recs = vec![
            ptr("_ipp._tcp.local", "Office._ipp._tcp.local"),
            ptr("_smb._tcp.local", "NAS._smb._tcp.local"),
        ];
        assert_eq!(
            mdns_answer(&answer(recs), &net(), &services(&[])),
            Err(Drop::NotAllowed)
        );
    }

    #[test]
    fn an_answer_naming_no_service_is_dropped() {
        let (n, t, d) = a("192.168.1.20");
        assert_eq!(
            mdns_answer(&answer(vec![(n.into(), t, d)]), &net(), &services(&[])),
            Err(Drop::NoService)
        );
    }

    #[test]
    fn a_query_is_not_an_answer_and_an_answer_is_not_a_query() {
        let q = dns(false, &["_ipp._tcp.local"], &[]);
        assert_eq!(mdns_answer(&q, &net(), &services(&[])), Err(Drop::WrongDirection));
        let recs = vec![ptr("_ipp._tcp.local", "Office._ipp._tcp.local")];
        assert_eq!(mdns_query(&answer(recs), &services(&[])), Err(Drop::WrongDirection));
    }

    #[test]
    fn a_query_for_an_allowed_service_is_relayed_and_for_another_is_not() {
        let q = dns(false, &["_ipp._tcp.local"], &[]);
        assert_eq!(mdns_query(&q, &services(&[])), Ok(vec!["_ipp._tcp.local".to_string()]));
        let q = dns(false, &["_ipp._tcp.local", "_smb._tcp.local"], &[]);
        assert_eq!(mdns_query(&q, &services(&[])), Err(Drop::NotAllowed));
    }

    #[test]
    fn a_compression_loop_and_a_truncated_message_are_malformed_not_a_panic() {
        // A name that points at itself.
        let mut looped = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        looped.extend([0xC0, 12, 0, 12, 0, 1, 0, 0, 0, 1, 0, 0]);
        assert_eq!(mdns_answer(&looped, &net(), &services(&[])), Err(Drop::Malformed));
        assert_eq!(mdns_answer(&[0, 1, 2], &net(), &services(&[])), Err(Drop::Malformed));
        let whole = answer(vec![ptr("_ipp._tcp.local", "Office._ipp._tcp.local")]);
        for end in 0..whole.len() {
            let _ = mdns_answer(&whole[..end], &net(), &services(&[]));
        }
    }

    #[test]
    fn a_compressed_name_is_followed() {
        // PTR whose owner is spelled once and then pointed at.
        let mut msg = vec![0, 0, 0x84, 0, 0, 0, 0, 2, 0, 0, 0, 0];
        let owner = msg.len() as u8;
        msg.extend(name("_ipp._tcp.local"));
        msg.extend([0, 12, 0x80, 1, 0, 0, 0, 120, 0, 2, 0xC0, owner]);
        msg.extend([0xC0, owner, 0, 12, 0x80, 1, 0, 0, 0, 120, 0, 2, 0xC0, owner]);
        assert_eq!(
            mdns_answer(&msg, &net(), &services(&[])),
            Ok(vec!["_ipp._tcp.local".to_string()])
        );
    }

    fn ssdp(start: &str, headers: &[(&str, &str)]) -> Vec<u8> {
        let mut out = format!("{start}\r\n");
        for (k, v) in headers {
            out.push_str(&format!("{k}: {v}\r\n"));
        }
        out.push_str("\r\n");
        out.into_bytes()
    }

    #[test]
    fn an_ssdp_notify_for_an_allowed_type_with_a_location_inside_the_offer_is_relayed() {
        let p = ssdp(
            "NOTIFY * HTTP/1.1",
            &[("NT", "upnp:rootdevice"), ("LOCATION", "http://192.168.1.9:49152/d.xml")],
        );
        assert_eq!(
            ssdp_answer(&p, &net(), &services(&[])),
            Ok("upnp:rootdevice".to_string())
        );
    }

    #[test]
    fn an_ssdp_location_outside_the_offer_or_a_host_name_is_dropped() {
        let out = ssdp(
            "NOTIFY * HTTP/1.1",
            &[("NT", "upnp:rootdevice"), ("LOCATION", "http://10.1.1.1/d.xml")],
        );
        assert_eq!(ssdp_answer(&out, &net(), &services(&[])), Err(Drop::OutsideOffer));
        let named = ssdp(
            "NOTIFY * HTTP/1.1",
            &[("NT", "upnp:rootdevice"), ("LOCATION", "http://tv.local/d.xml")],
        );
        assert_eq!(ssdp_answer(&named, &net(), &services(&[])), Err(Drop::OutsideOffer));
    }

    #[test]
    fn an_ssdp_answer_of_another_type_is_not_allowed() {
        let p = ssdp(
            "HTTP/1.1 200 OK",
            &[
                ("ST", "urn:schemas-upnp-org:device:InternetGatewayDevice:1"),
                ("LOCATION", "http://192.168.1.1/d.xml"),
            ],
        );
        assert_eq!(ssdp_answer(&p, &net(), &services(&[])), Err(Drop::NotAllowed));
    }

    #[test]
    fn an_ssdp_search_is_relayed_for_an_allowed_type_and_ssdp_all() {
        let ok = ssdp("M-SEARCH * HTTP/1.1", &[("MAN", "\"ssdp:discover\""), ("ST", "upnp:rootdevice")]);
        assert_eq!(ssdp_query(&ok, &services(&[])), Ok("upnp:rootdevice".to_string()));
        let all = ssdp("M-SEARCH * HTTP/1.1", &[("ST", "ssdp:all")]);
        assert_eq!(ssdp_query(&all, &services(&[])), Ok("ssdp:all".to_string()));
        let other = ssdp("M-SEARCH * HTTP/1.1", &[("ST", "urn:x:device:Y:1")]);
        assert_eq!(ssdp_query(&other, &services(&[])), Err(Drop::NotAllowed));
        let notify = ssdp("NOTIFY * HTTP/1.1", &[("NT", "upnp:rootdevice")]);
        assert_eq!(ssdp_query(&notify, &services(&[])), Err(Drop::WrongDirection));
    }

    #[test]
    fn a_bucket_gives_its_burst_then_refills_at_its_rate() {
        let t0 = Instant::now();
        let mut b = Bucket::new(10, 3, t0);
        assert!([b.take(t0), b.take(t0), b.take(t0)].iter().all(|&ok| ok));
        assert!(!b.take(t0));
        assert!(b.take(t0 + Duration::from_millis(150)));
        assert!(!b.take(t0 + Duration::from_millis(150)));
    }

    fn gate(t0: Instant) -> Gate {
        Gate::new(net(), vec!["192.168.1.2".parse().unwrap()], t0)
    }

    #[test]
    fn the_gate_refuses_a_source_outside_the_offer_and_its_own_address() {
        let t0 = Instant::now();
        let mut g = gate(t0);
        assert_eq!(g.admit("10.0.0.1".parse().unwrap(), b"x", t0), Err(Drop::SourceOutsideOffer));
        assert_eq!(g.admit("192.168.1.2".parse().unwrap(), b"x", t0), Err(Drop::SourceOutsideOffer));
        assert_eq!(g.admit("192.168.1.9".parse().unwrap(), b"x", t0), Ok(()));
    }

    #[test]
    fn the_gate_drops_a_repeat_within_two_seconds_and_not_after() {
        let t0 = Instant::now();
        let mut g = gate(t0);
        let src = "192.168.1.9".parse().unwrap();
        assert_eq!(g.admit(src, b"same", t0), Ok(()));
        assert_eq!(g.admit(src, b"same", t0 + Duration::from_secs(1)), Err(Drop::Duplicate));
        assert_eq!(g.admit(src, b"same", t0 + Duration::from_secs(3)), Ok(()));
    }

    #[test]
    fn one_chatty_source_is_limited_without_taking_the_others_share() {
        let t0 = Instant::now();
        let mut g = gate(t0);
        let chatty: IpAddr = "192.168.1.9".parse().unwrap();
        let quiet: IpAddr = "192.168.1.10".parse().unwrap();
        let sent = (0..30u8)
            .filter(|i| g.admit(chatty, &[*i], t0).is_ok())
            .count();
        assert!((5..=10).contains(&sent), "the per-source burst bounds it: {sent}");
        assert_eq!(g.admit(chatty, b"more", t0), Err(Drop::RateLimited));
        assert_eq!(g.admit(quiet, b"hello", t0), Ok(()));
    }

    #[test]
    fn an_oversized_datagram_is_too_big() {
        let t0 = Instant::now();
        let mut g = gate(t0);
        let big = vec![0u8; MAX_DATAGRAM + 1];
        assert_eq!(g.admit("192.168.1.9".parse().unwrap(), &big, t0), Err(Drop::TooBig));
    }
}
