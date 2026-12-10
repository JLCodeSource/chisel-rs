//! The discovery relay's checks (decision 0013 §16): which mDNS and SSDP datagrams of an
//! offered LAN may cross the offer. Pure functions over bytes, with no sockets, so the
//! client's relay and its tests share them. chisel-rs only; nothing here touches the wire.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::str::FromStr;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::prefix::Prefix;

/// The largest datagram relayed: no fragments (0013 §16.4).
pub const MAX_DATAGRAM: usize = 1472;

/// The mDNS service types relayed when an offer asks for discovery and names none
/// (0013 §16.3): printers, casting, Home Assistant and web UIs. File sharing and remote login
/// are never here.
const BUILT_IN_MDNS: &[&str] = &[
    "_ipp._tcp",
    "_ipps._tcp",
    "_printer._tcp",
    "_scanner._tcp",
    "_googlecast._tcp",
    "_airplay._tcp",
    "_raop._tcp",
    "_home-assistant._tcp",
    "_http._tcp",
    "_https._tcp",
];

/// The SSDP types relayed by default.
const BUILT_IN_SSDP: &[&str] = &[
    "upnp:rootdevice",
    "urn:schemas-upnp-org:device:mediarenderer:1",
    "urn:schemas-upnp-org:device:mediaserver:1",
];

/// How many records a message may hold before it is called malformed.
const MAX_RECORDS: usize = 128;
/// How many compression pointers one name may follow.
const MAX_JUMPS: usize = 16;
/// Datagrams a source may send at once, and per second.
const SOURCE_RATE: u32 = 5;
/// The offer's rate and burst for one kind (0013 §16.4).
pub const KIND_RATE: u32 = 20;
pub const KIND_BURST: u32 = 40;
/// How long an identical datagram is held back.
const DUPLICATE_WINDOW: Duration = Duration::from_secs(2);
/// Bounds on what the gate remembers.
const MAX_SOURCES: usize = 1024;
const MAX_SEEN: usize = 512;

/// Which protocol a datagram belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Mdns,
    Ssdp,
}

/// Why a datagram was not relayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dropped {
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
    /// The source address is outside the offer, or is the relay's own.
    SourceOutsideOffer,
    RateLimited,
    Duplicate,
}

/// An allowlist of service types: mDNS names such as `_ipp._tcp`, SSDP `ST`/`NT` values, or `*`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Services {
    mdns: Vec<String>,
    ssdp: Vec<String>,
    all: bool,
}

impl Services {
    /// The allowlist `list`; an empty list is the built-in one. Entries starting with `_` are
    /// mDNS types (with or without `.local`), `*` is everything, the rest are SSDP types.
    pub fn new(list: &[String]) -> Services {
        let mut services = Services {
            mdns: Vec::new(),
            ssdp: Vec::new(),
            all: false,
        };
        let built_in = || {
            BUILT_IN_MDNS
                .iter()
                .chain(BUILT_IN_SSDP)
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        };
        let list = if list.is_empty() {
            built_in()
        } else {
            list.to_vec()
        };
        for entry in list {
            let entry = entry.trim().to_ascii_lowercase();
            if entry == "*" {
                services.all = true;
            } else if entry.starts_with('_') {
                services.mdns.push(strip_local(&entry).to_string());
            } else {
                services.ssdp.push(entry);
            }
        }
        services
    }

    /// Whether the mDNS name `name` is a listed service type, or an instance of one.
    pub fn allows_mdns(&self, name: &str) -> bool {
        let name = name.to_ascii_lowercase();
        let name = strip_local(&name);
        self.all
            || self.mdns.iter().any(|t| {
                name == t
                    || name
                        .strip_suffix(t.as_str())
                        .is_some_and(|h| h.ends_with('.'))
            })
    }

    /// Whether this list permits `entry`, an mDNS type, an SSDP type or `*`: what a rule's
    /// list lets an offer ask for (0013 §16.2).
    pub fn permits(&self, entry: &str) -> bool {
        if entry == "*" {
            self.all
        } else if entry.starts_with('_') {
            self.allows_mdns(entry)
        } else {
            self.allows_ssdp(entry)
        }
    }

    /// Whether the SSDP type `st` (an `ST` or `NT` value) is listed.
    pub fn allows_ssdp(&self, st: &str) -> bool {
        self.all || self.ssdp.iter().any(|t| t.eq_ignore_ascii_case(st.trim()))
    }
}

/// `name` without a trailing dot and a trailing `.local`.
fn strip_local(name: &str) -> &str {
    let name = name.trim_end_matches('.');
    name.strip_suffix(".local").unwrap_or(name)
}

/// The DNS message `packet`, read as far as the checks need.
struct Message<'a> {
    packet: &'a [u8],
    response: bool,
    questions: Vec<String>,
    records: Vec<Record>,
}

struct Record {
    owner: String,
    typ: u16,
    /// The address in an A or AAAA record.
    address: Option<IpAddr>,
    /// The name in a PTR record's data.
    target: Option<String>,
}

impl<'a> Message<'a> {
    fn parse(packet: &'a [u8]) -> Result<Message<'a>, Dropped> {
        if packet.len() < 12 {
            return Err(Dropped::Malformed);
        }
        let count = |at: usize| usize::from(u16::from_be_bytes([packet[at], packet[at + 1]]));
        let (qd, rest) = (count(4), count(6) + count(8) + count(10));
        if qd > MAX_RECORDS || rest > MAX_RECORDS {
            return Err(Dropped::Malformed);
        }
        let mut msg = Message {
            packet,
            response: packet[2] & 0x80 != 0,
            questions: Vec::new(),
            records: Vec::new(),
        };
        let mut at = 12;
        for _ in 0..qd {
            let (name, next) = msg.name(at)?;
            msg.questions.push(name);
            at = next
                .checked_add(4)
                .filter(|&n| n <= packet.len())
                .ok_or(Dropped::Malformed)?;
        }
        for _ in 0..rest {
            at = msg.record(at)?;
        }
        Ok(msg)
    }

    /// The record at `at`; its end.
    fn record(&mut self, at: usize) -> Result<usize, Dropped> {
        let (owner, at) = self.name(at)?;
        let fixed = self.packet.get(at..at + 10).ok_or(Dropped::Malformed)?;
        let typ = u16::from_be_bytes([fixed[0], fixed[1]]);
        let len = usize::from(u16::from_be_bytes([fixed[8], fixed[9]]));
        let (start, end) = (at + 10, at + 10 + len);
        let data = self.packet.get(start..end).ok_or(Dropped::Malformed)?;
        let address = match (typ, data.len()) {
            (1, 4) => Some(IpAddr::V4(Ipv4Addr::new(
                data[0], data[1], data[2], data[3],
            ))),
            (28, 16) => Some(IpAddr::V6(Ipv6Addr::from(
                <[u8; 16]>::try_from(data).unwrap(),
            ))),
            (1 | 28, _) => return Err(Dropped::Malformed),
            _ => None,
        };
        let target = (typ == 12)
            .then(|| self.name(start))
            .transpose()?
            .map(|(n, _)| n);
        self.records.push(Record {
            owner,
            typ,
            address,
            target,
        });
        Ok(end)
    }

    /// The name at `at`, lower case and dotted, following compression pointers; where the name
    /// ends in place.
    fn name(&self, at: usize) -> Result<(String, usize), Dropped> {
        let (mut pos, mut end, mut jumps) = (at, None, 0);
        let mut name = String::new();
        loop {
            let len = *self.packet.get(pos).ok_or(Dropped::Malformed)?;
            match len {
                0 => {
                    return Ok((name, end.unwrap_or(pos + 1)));
                }
                l if l & 0xC0 == 0xC0 => {
                    let low = *self.packet.get(pos + 1).ok_or(Dropped::Malformed)?;
                    end.get_or_insert(pos + 2);
                    jumps += 1;
                    if jumps > MAX_JUMPS {
                        return Err(Dropped::Malformed);
                    }
                    pos = usize::from(l & 0x3F) << 8 | usize::from(low);
                }
                l if l & 0xC0 == 0 => {
                    let label = self
                        .packet
                        .get(pos + 1..pos + 1 + usize::from(l))
                        .ok_or(Dropped::Malformed)?;
                    if !name.is_empty() {
                        name.push('.');
                    }
                    name.push_str(&String::from_utf8_lossy(label).to_ascii_lowercase());
                    if name.len() > 255 {
                        return Err(Dropped::Malformed);
                    }
                    pos += 1 + usize::from(l);
                }
                _ => return Err(Dropped::Malformed),
            }
        }
    }
}

/// The service type inside `name`: from its first `_` label on, `.local` kept.
fn service_type(name: &str) -> Option<String> {
    let at = name
        .split('.')
        .scan(0, |off, label| {
            let here = *off;
            *off += label.len() + 1;
            Some((here, label))
        })
        .find(|(_, label)| label.starts_with('_'))?
        .0;
    Some(name[at..].to_string())
}

/// Each name, if it is allowed: its service types, or why not.
fn types_of<'n>(
    names: impl Iterator<Item = &'n String>,
    services: &Services,
) -> Result<Vec<String>, Dropped> {
    let mut types = Vec::new();
    for name in names {
        if !services.allows_mdns(name) {
            return Err(Dropped::NotAllowed);
        }
        let typ = service_type(name).unwrap_or_else(|| name.clone());
        if !types.contains(&typ) {
            types.push(typ);
        }
    }
    Ok(types)
}

/// A multicast DNS answer from the LAN: the service types it carries, when every service it
/// names is allowed and every address it holds lies inside `net` (0013 §16.1, §16.4).
pub fn mdns_answer(
    packet: &[u8],
    net: &Prefix,
    services: &Services,
) -> Result<Vec<String>, Dropped> {
    let msg = Message::parse(packet)?;
    if !msg.response {
        return Err(Dropped::WrongDirection);
    }
    // Service records name their service; PTR data names an instance of one.
    let owners = msg
        .records
        .iter()
        .filter(|r| matches!(r.typ, 12 | 16 | 33))
        .map(|r| &r.owner)
        .chain(msg.records.iter().filter_map(|r| r.target.as_ref()));
    let types = types_of(owners, services)?;
    if msg
        .records
        .iter()
        .filter_map(|r| r.address)
        .any(|ip| !net.contains(ip))
    {
        return Err(Dropped::OutsideOffer);
    }
    if types.is_empty() {
        return Err(Dropped::NoService);
    }
    Ok(types)
}

/// A multicast DNS query from a VPN client: the service types it asks for, when each is allowed.
pub fn mdns_query(packet: &[u8], services: &Services) -> Result<Vec<String>, Dropped> {
    let msg = Message::parse(packet)?;
    if msg.response {
        return Err(Dropped::WrongDirection);
    }
    let types = types_of(msg.questions.iter(), services)?;
    if types.is_empty() {
        return Err(Dropped::NoService);
    }
    Ok(types)
}

/// An SSDP message's headers: lower-case name, trimmed value.
type Headers<'a> = Vec<(String, &'a str)>;

/// The SSDP message `packet`: its start line and headers (names lower case).
fn ssdp_message(packet: &[u8]) -> Result<(&str, Headers<'_>), Dropped> {
    let text = std::str::from_utf8(packet).map_err(|_| Dropped::Malformed)?;
    let mut lines = text.split("\r\n");
    let start = lines
        .next()
        .filter(|l| !l.is_empty())
        .ok_or(Dropped::Malformed)?;
    let headers = lines
        .take_while(|l| !l.is_empty())
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim()))
        .collect();
    Ok((start, headers))
}

fn header<'m>(headers: &'m [(String, &'m str)], name: &str) -> Option<&'m str> {
    headers.iter().find(|(k, _)| k == name).map(|&(_, v)| v)
}

/// The headers that carry a URL to a device.
const LOCATIONS: [&str; 3] = ["location", "securelocation.upnp.org", "al"];

/// Whether `url` names an address inside `net` (a host name is not an address).
fn url_inside(url: &str, net: &Prefix) -> bool {
    url_host(url).is_some_and(|ip| net.contains(ip))
}

/// The address `url` names; a host name is none.
fn url_host(url: &str) -> Option<IpAddr> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?']).next().unwrap_or("");
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => authority.split(':').next().unwrap_or(""),
    };
    host.parse().ok()
}

/// An SSDP `NOTIFY` or search response from the LAN: its `NT` or `ST`, when it is allowed and
/// its `LOCATION` is an address inside `net`.
pub fn ssdp_answer(packet: &[u8], net: &Prefix, services: &Services) -> Result<String, Dropped> {
    let (start, headers) = ssdp_message(packet)?;
    let typ = if start.starts_with("NOTIFY ") {
        header(&headers, "nt")
    } else if start.starts_with("HTTP/1.1 200") {
        header(&headers, "st")
    } else if start.starts_with("M-SEARCH ") {
        return Err(Dropped::WrongDirection);
    } else {
        return Err(Dropped::Malformed);
    };
    let typ = typ.ok_or(Dropped::NoService)?;
    if !services.allows_ssdp(typ) {
        return Err(Dropped::NotAllowed);
    }
    let goodbye = header(&headers, "nts") == Some("ssdp:byebye");
    let mut found = headers
        .iter()
        .filter(|(k, _)| LOCATIONS.contains(&k.as_str()))
        .peekable();
    if found.peek().is_none() && !goodbye {
        return Err(Dropped::OutsideOffer);
    }
    if found.any(|(_, url)| !url_inside(url, net)) {
        return Err(Dropped::OutsideOffer);
    }
    Ok(typ.to_string())
}

/// An SSDP `M-SEARCH` from a VPN client: its `ST`, when it is allowed (`ssdp:all` always is).
pub fn ssdp_query(packet: &[u8], services: &Services) -> Result<String, Dropped> {
    let (start, headers) = ssdp_message(packet)?;
    if start.starts_with("NOTIFY ") || start.starts_with("HTTP/") {
        return Err(Dropped::WrongDirection);
    }
    if !start.starts_with("M-SEARCH ") {
        return Err(Dropped::Malformed);
    }
    let st = header(&headers, "st").ok_or(Dropped::NoService)?;
    if st.eq_ignore_ascii_case("ssdp:all") || services.allows_ssdp(st) {
        Ok(st.to_string())
    } else {
        Err(Dropped::NotAllowed)
    }
}

/// What an offer asks the relay to carry (0013 §16.2): the kinds, and the service types
/// (empty: the built-in list). Text form `KIND[,KIND][=TYPE;TYPE]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Discovery {
    #[serde(rename = "Kinds")]
    kinds: Vec<Kind>,
    #[serde(rename = "Services", default, skip_serializing_if = "Vec::is_empty")]
    services: Vec<String>,
}

impl Discovery {
    pub fn new(kinds: Vec<Kind>, services: Vec<String>) -> Discovery {
        Discovery { kinds, services }
    }

    pub fn kinds(&self) -> &[Kind] {
        &self.kinds
    }

    pub fn services(&self) -> &[String] {
        &self.services
    }
}

impl FromStr for Discovery {
    type Err = String;

    fn from_str(s: &str) -> Result<Discovery, String> {
        let (kinds, services) = match s.split_once('=') {
            Some((kinds, services)) => (kinds, Some(services)),
            None => (s, None),
        };
        let kinds = kinds
            .split(',')
            .map(|k| match k.trim() {
                "mdns" => Ok(Kind::Mdns),
                "ssdp" => Ok(Kind::Ssdp),
                other => Err(format!("discovery kind {other:?} must be mdns or ssdp")),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let services = match services {
            Some(list) => list
                .split(';')
                .map(|t| service_entry(t.trim()))
                .collect::<Result<Vec<_>, _>>()?,
            None => Vec::new(),
        };
        Discovery::new(kinds, services).checked()
    }
}

/// One service entry as kept: lower case, no spaces.
fn service_entry(entry: &str) -> Result<String, String> {
    if entry.is_empty()
        || entry.len() > 253
        || entry.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(format!("discovery service {entry:?} is not a service type"));
    }
    Ok(entry.to_ascii_lowercase())
}

impl Discovery {
    /// `self` when it names at least one kind, once each, and valid services.
    pub fn checked(self) -> Result<Discovery, String> {
        if self.kinds.is_empty() {
            return Err("discovery names no kind".into());
        }
        if self
            .kinds
            .iter()
            .enumerate()
            .any(|(i, k)| self.kinds[..i].contains(k))
        {
            return Err("discovery names a kind twice".into());
        }
        self.services
            .iter()
            .try_for_each(|t| service_entry(t).map(drop))?;
        Ok(self)
    }

    /// Whether everything this asks for lies inside what `rule` allows (0013 §16.2): its kinds
    /// are the rule's, and each of its service types (the built-in ones when it names none) is
    /// permitted by the rule's list (the built-in list when the rule names none).
    pub fn within(&self, rule: &Discovery) -> bool {
        let ceiling = Services::new(&rule.services);
        let wanted: Vec<String> = if self.services.is_empty() {
            built_in_for(&self.kinds)
        } else {
            self.services.clone()
        };
        self.kinds.iter().all(|k| rule.kinds.contains(k))
            && wanted.iter().all(|entry| ceiling.permits(entry))
    }
}

/// The built-in service types of `kinds`.
fn built_in_for(kinds: &[Kind]) -> Vec<String> {
    let mdns = kinds.contains(&Kind::Mdns).then_some(BUILT_IN_MDNS);
    let ssdp = kinds.contains(&Kind::Ssdp).then_some(BUILT_IN_SSDP);
    mdns.into_iter()
        .chain(ssdp)
        .flatten()
        .map(ToString::to_string)
        .collect()
}

impl fmt::Display for Discovery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kinds: Vec<&str> = self
            .kinds
            .iter()
            .map(|k| match k {
                Kind::Mdns => "mdns",
                Kind::Ssdp => "ssdp",
            })
            .collect();
        write!(f, "{}", kinds.join(","))?;
        if !self.services.is_empty() {
            write!(f, "={}", self.services.join(";"))?;
        }
        Ok(())
    }
}

/// Every address a datagram carries: A and AAAA records, or the `LOCATION` family of headers.
/// Empty for anything that does not parse.
pub fn addresses(kind: Kind, packet: &[u8]) -> Vec<IpAddr> {
    match kind {
        Kind::Mdns => Message::parse(packet)
            .map(|m| m.records.iter().filter_map(|r| r.address).collect())
            .unwrap_or_default(),
        Kind::Ssdp => ssdp_message(packet)
            .map(|(_, headers)| {
                headers
                    .iter()
                    .filter(|(k, _)| LOCATIONS.contains(&k.as_str()))
                    .filter_map(|(_, url)| url_host(url))
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// A frame of the `vpn-disc@D` channel (0013 §16.8): the kind and the datagram, as the body of
/// a length-prefixed message (the length is the channel's).
pub fn encode_frame(kind: Kind, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(1 + payload.len());
    body.push(match kind {
        Kind::Mdns => 1,
        Kind::Ssdp => 2,
    });
    body.extend_from_slice(payload);
    body
}

/// The kind and datagram of a frame body; `None` for an unknown kind or an empty body.
pub fn decode_frame(body: &[u8]) -> Option<(Kind, &[u8])> {
    let (kind, payload) = body.split_first()?;
    match kind {
        1 => Some((Kind::Mdns, payload)),
        2 => Some((Kind::Ssdp, payload)),
        _ => None,
    }
}

/// A token bucket.
#[derive(Debug, Clone)]
pub struct Bucket {
    per_second: f64,
    burst: f64,
    tokens: f64,
    last: Instant,
}

impl Bucket {
    pub fn new(per_second: u32, burst: u32, now: Instant) -> Bucket {
        Bucket {
            per_second: f64::from(per_second),
            burst: f64::from(burst),
            tokens: f64::from(burst),
            last: now,
        }
    }

    /// Takes a token if there is one.
    pub fn take(&mut self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now.max(self.last);
        self.tokens = (self.tokens + elapsed * self.per_second).min(self.burst);
        let ok = self.tokens >= 1.0;
        if ok {
            self.tokens -= 1.0;
        }
        ok
    }
}

/// The size, source, rate and duplicate checks of one offer and kind (0013 §16.4 steps 1, 2,
/// 5 and 6).
#[derive(Debug)]
pub struct Gate {
    net: Prefix,
    own: Vec<SocketAddr>,
    kind: Bucket,
    sources: HashMap<IpAddr, Bucket>,
    seen: VecDeque<(u64, Instant)>,
}

impl Gate {
    pub fn new(net: Prefix, own: Vec<SocketAddr>, now: Instant) -> Gate {
        Gate {
            net,
            own,
            kind: Bucket::new(KIND_RATE, KIND_BURST, now),
            sources: HashMap::new(),
            seen: VecDeque::new(),
        }
    }

    /// Whether the datagram from `src` may be relayed at `now`.
    pub fn admit(&mut self, src: SocketAddr, packet: &[u8], now: Instant) -> Result<(), Dropped> {
        if packet.len() > MAX_DATAGRAM {
            return Err(Dropped::TooBig);
        }
        // The relay's own sockets are told by address and port: the offering host's other
        // ports are LAN hosts like any other.
        if !self.net.contains(src.ip()) || self.own.contains(&src) {
            return Err(Dropped::SourceOutsideOffer);
        }
        let digest = {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (src, packet).hash(&mut h);
            h.finish()
        };
        // Entries are in time order, so the expired ones are all at the front.
        while self
            .seen
            .front()
            .is_some_and(|&(_, at)| now.saturating_duration_since(at) >= DUPLICATE_WINDOW)
        {
            self.seen.pop_front();
        }
        if self.seen.iter().any(|&(d, _)| d == digest) {
            return Err(Dropped::Duplicate);
        }
        if self.sources.len() >= MAX_SOURCES {
            self.sources.clear();
        }
        let source = self
            .sources
            .entry(src.ip())
            .or_insert_with(|| Bucket::new(SOURCE_RATE, SOURCE_RATE, now));
        if !source.take(now) || !self.kind.take(now) {
            return Err(Dropped::RateLimited);
        }
        if self.seen.len() >= MAX_SEEN {
            self.seen.pop_front();
        }
        self.seen.push_back((digest, now));
        Ok(())
    }
}

/// Datagrams to test with: what a printer, a client and a TV send (0013 §16). For tests of this
/// crate and the ones above it; nothing in the product calls it.
#[doc(hidden)]
pub mod samples {
    use std::net::IpAddr;

    fn name(n: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for label in n.split('.') {
            out.push(label.len() as u8);
            out.extend(label.as_bytes());
        }
        out.push(0);
        out
    }

    fn message(response: bool, questions: &[&str], records: &[(String, u16, Vec<u8>)]) -> Vec<u8> {
        let mut out = vec![0, 0, if response { 0x84 } else { 0 }, 0];
        out.extend((questions.len() as u16).to_be_bytes());
        out.extend((records.len() as u16).to_be_bytes());
        out.extend([0, 0, 0, 0]);
        for q in questions {
            out.extend(name(q));
            out.extend([0, 12, 0, 1]);
        }
        for (owner, typ, rdata) in records {
            out.extend(name(owner));
            out.extend(typ.to_be_bytes());
            out.extend([0x80, 1, 0, 0, 0, 120]);
            out.extend((rdata.len() as u16).to_be_bytes());
            out.extend(rdata);
        }
        out
    }

    /// An mDNS answer announcing `service` (`_ipp._tcp.local`), with an address record for each of
    /// `ips`.
    pub fn mdns_answer(service: &str, ips: &[IpAddr]) -> Vec<u8> {
        let mut records = vec![(service.to_string(), 12, name(&format!("Office.{service}")))];
        for ip in ips {
            let (typ, data) = match ip {
                IpAddr::V4(v4) => (1, v4.octets().to_vec()),
                IpAddr::V6(v6) => (28, v6.octets().to_vec()),
            };
            records.push(("printer.local".to_string(), typ, data));
        }
        message(true, &[], &records)
    }

    /// An mDNS query for `service`.
    pub fn mdns_query(service: &str) -> Vec<u8> {
        message(false, &[service], &[])
    }

    /// An SSDP `NOTIFY` of type `nt` located at `location`.
    pub fn ssdp_notify(nt: &str, location: &str) -> Vec<u8> {
        format!("NOTIFY * HTTP/1.1\r\nNT: {nt}\r\nLOCATION: {location}\r\n\r\n").into_bytes()
    }

    /// An SSDP `M-SEARCH` for `st`.
    pub fn ssdp_search(st: &str) -> Vec<u8> {
        format!("M-SEARCH * HTTP/1.1\r\nMAN: \"ssdp:discover\"\r\nST: {st}\r\n\r\n").into_bytes()
    }
}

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
        let records: Vec<(&str, u16, Vec<u8>)> = records
            .iter()
            .map(|(n, t, d)| (n.as_str(), *t, d.clone()))
            .collect();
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
        let recs = vec![
            ptr("_ipp._tcp.local", "Office._ipp._tcp.local"),
            (n.into(), t, d),
        ];
        assert_eq!(
            mdns_answer(&answer(recs), &net(), &services(&[])),
            Err(Dropped::OutsideOffer)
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
            Err(Dropped::OutsideOffer)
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
            Err(Dropped::NotAllowed)
        );
    }

    #[test]
    fn an_answer_naming_no_service_is_dropped() {
        let (n, t, d) = a("192.168.1.20");
        assert_eq!(
            mdns_answer(&answer(vec![(n.into(), t, d)]), &net(), &services(&[])),
            Err(Dropped::NoService)
        );
    }

    #[test]
    fn a_query_is_not_an_answer_and_an_answer_is_not_a_query() {
        let q = dns(false, &["_ipp._tcp.local"], &[]);
        assert_eq!(
            mdns_answer(&q, &net(), &services(&[])),
            Err(Dropped::WrongDirection)
        );
        let recs = vec![ptr("_ipp._tcp.local", "Office._ipp._tcp.local")];
        assert_eq!(
            mdns_query(&answer(recs), &services(&[])),
            Err(Dropped::WrongDirection)
        );
    }

    #[test]
    fn a_query_for_an_allowed_service_is_relayed_and_for_another_is_not() {
        let q = dns(false, &["_ipp._tcp.local"], &[]);
        assert_eq!(
            mdns_query(&q, &services(&[])),
            Ok(vec!["_ipp._tcp.local".to_string()])
        );
        let q = dns(false, &["_ipp._tcp.local", "_smb._tcp.local"], &[]);
        assert_eq!(mdns_query(&q, &services(&[])), Err(Dropped::NotAllowed));
    }

    #[test]
    fn a_compression_loop_and_a_truncated_message_are_malformed_not_a_panic() {
        // A name that points at itself.
        let mut looped = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        looped.extend([0xC0, 12, 0, 12, 0, 1, 0, 0, 0, 1, 0, 0]);
        assert_eq!(
            mdns_answer(&looped, &net(), &services(&[])),
            Err(Dropped::Malformed)
        );
        assert_eq!(
            mdns_answer(&[0, 1, 2], &net(), &services(&[])),
            Err(Dropped::Malformed)
        );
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
            &[
                ("NT", "upnp:rootdevice"),
                ("LOCATION", "http://192.168.1.9:49152/d.xml"),
            ],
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
            &[
                ("NT", "upnp:rootdevice"),
                ("LOCATION", "http://10.1.1.1/d.xml"),
            ],
        );
        assert_eq!(
            ssdp_answer(&out, &net(), &services(&[])),
            Err(Dropped::OutsideOffer)
        );
        let named = ssdp(
            "NOTIFY * HTTP/1.1",
            &[
                ("NT", "upnp:rootdevice"),
                ("LOCATION", "http://tv.local/d.xml"),
            ],
        );
        assert_eq!(
            ssdp_answer(&named, &net(), &services(&[])),
            Err(Dropped::OutsideOffer)
        );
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
        assert_eq!(
            ssdp_answer(&p, &net(), &services(&[])),
            Err(Dropped::NotAllowed)
        );
    }

    #[test]
    fn an_ssdp_search_is_relayed_for_an_allowed_type_and_ssdp_all() {
        let ok = ssdp(
            "M-SEARCH * HTTP/1.1",
            &[("MAN", "\"ssdp:discover\""), ("ST", "upnp:rootdevice")],
        );
        assert_eq!(
            ssdp_query(&ok, &services(&[])),
            Ok("upnp:rootdevice".to_string())
        );
        let all = ssdp("M-SEARCH * HTTP/1.1", &[("ST", "ssdp:all")]);
        assert_eq!(ssdp_query(&all, &services(&[])), Ok("ssdp:all".to_string()));
        let other = ssdp("M-SEARCH * HTTP/1.1", &[("ST", "urn:x:device:Y:1")]);
        assert_eq!(ssdp_query(&other, &services(&[])), Err(Dropped::NotAllowed));
        let notify = ssdp("NOTIFY * HTTP/1.1", &[("NT", "upnp:rootdevice")]);
        assert_eq!(
            ssdp_query(&notify, &services(&[])),
            Err(Dropped::WrongDirection)
        );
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
        Gate::new(net(), vec!["192.168.1.2:40000".parse().unwrap()], t0)
    }

    fn sock(ip: &str) -> SocketAddr {
        SocketAddr::new(ip.parse().unwrap(), 5353)
    }

    #[test]
    fn the_gate_refuses_a_source_outside_the_offer_and_its_own_socket() {
        let t0 = Instant::now();
        let mut g = gate(t0);
        assert_eq!(
            g.admit(sock("10.0.0.1"), b"x", t0),
            Err(Dropped::SourceOutsideOffer)
        );
        let own = "192.168.1.2:40000".parse().unwrap();
        assert_eq!(g.admit(own, b"x", t0), Err(Dropped::SourceOutsideOffer));
        assert_eq!(g.admit(sock("192.168.1.9"), b"x", t0), Ok(()));
    }

    /// The offering host is itself on the LAN: its other sockets (a printer, a cast
    /// receiver) are hosts like any other; only the relay's own sockets are refused.
    #[test]
    fn the_offerers_other_ports_are_lan_hosts() {
        let t0 = Instant::now();
        let mut g = gate(t0);
        assert_eq!(g.admit(sock("192.168.1.2"), b"x", t0), Ok(()));
    }

    #[test]
    fn the_gate_drops_a_repeat_within_two_seconds_and_not_after() {
        let t0 = Instant::now();
        let mut g = gate(t0);
        let src = sock("192.168.1.9");
        assert_eq!(g.admit(src, b"same", t0), Ok(()));
        assert_eq!(
            g.admit(src, b"same", t0 + Duration::from_secs(1)),
            Err(Dropped::Duplicate)
        );
        assert_eq!(g.admit(src, b"same", t0 + Duration::from_secs(3)), Ok(()));
    }

    #[test]
    fn one_chatty_source_is_limited_without_taking_the_others_share() {
        let t0 = Instant::now();
        let mut g = gate(t0);
        let chatty = sock("192.168.1.9");
        let quiet = sock("192.168.1.10");
        let sent = (0..30u8)
            .filter(|i| g.admit(chatty, &[*i], t0).is_ok())
            .count();
        assert!(
            (5..=10).contains(&sent),
            "the per-source burst bounds it: {sent}"
        );
        assert_eq!(g.admit(chatty, b"more", t0), Err(Dropped::RateLimited));
        assert_eq!(g.admit(quiet, b"hello", t0), Ok(()));
    }

    #[test]
    fn an_oversized_datagram_is_too_big() {
        let t0 = Instant::now();
        let mut g = gate(t0);
        let big = vec![0u8; MAX_DATAGRAM + 1];
        assert_eq!(g.admit(sock("192.168.1.9"), &big, t0), Err(Dropped::TooBig));
    }

    #[test]
    fn discovery_reads_and_writes_its_kinds_and_services() {
        let d: Discovery = "mdns,ssdp=_IPP._tcp;upnp:rootdevice".parse().unwrap();
        assert_eq!(d.kinds(), [Kind::Mdns, Kind::Ssdp]);
        assert_eq!(d.services(), ["_ipp._tcp", "upnp:rootdevice"]);
        assert_eq!(d.to_string(), "mdns,ssdp=_ipp._tcp;upnp:rootdevice");
        let bare: Discovery = "mdns".parse().unwrap();
        assert!(bare.services().is_empty());
        assert_eq!(bare.to_string(), "mdns");
    }

    #[test]
    fn a_bad_discovery_is_an_error_not_a_default() {
        for bad in [
            "",
            "dns",
            "mdns,mdns",
            "mdns=",
            "=_ipp._tcp",
            "mdns=_ipp._tcp;;x",
            "mdns,",
        ] {
            assert!(bad.parse::<Discovery>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn discovery_round_trips_the_wire() {
        let d: Discovery = "ssdp=upnp:rootdevice".parse().unwrap();
        let json = serde_json::to_string(&d).unwrap();
        assert_eq!(json, r#"{"Kinds":["ssdp"],"Services":["upnp:rootdevice"]}"#);
        assert_eq!(serde_json::from_str::<Discovery>(&json).unwrap(), d);
        let bare: Discovery = "mdns".parse().unwrap();
        assert_eq!(
            serde_json::to_string(&bare).unwrap(),
            r#"{"Kinds":["mdns"]}"#
        );
    }

    #[test]
    fn the_addresses_of_a_datagram_are_listed() {
        let (n, t, d) = a("192.168.1.20");
        let ll: std::net::Ipv6Addr = "fe80::1".parse().unwrap();
        let recs = vec![
            ptr("_ipp._tcp.local", "Office._ipp._tcp.local"),
            (n.into(), t, d),
            ("printer.local".into(), 28, ll.octets().to_vec()),
        ];
        assert_eq!(
            addresses(Kind::Mdns, &answer(recs)),
            ["192.168.1.20".parse::<IpAddr>().unwrap(), ll.into()]
        );
        let p = ssdp(
            "NOTIFY * HTTP/1.1",
            &[
                ("NT", "upnp:rootdevice"),
                ("LOCATION", "http://192.168.1.9:80/d.xml"),
            ],
        );
        assert_eq!(
            addresses(Kind::Ssdp, &p),
            ["192.168.1.9".parse::<IpAddr>().unwrap()]
        );
        assert!(addresses(Kind::Mdns, b"junk").is_empty());
    }

    #[test]
    fn a_frame_round_trips_and_a_bad_one_is_none() {
        for kind in [Kind::Mdns, Kind::Ssdp] {
            let body = encode_frame(kind, b"payload");
            assert_eq!(decode_frame(&body), Some((kind, &b"payload"[..])));
        }
        assert_eq!(decode_frame(&[]), None);
        assert_eq!(decode_frame(&[9, 1, 2]), None);
    }
}
