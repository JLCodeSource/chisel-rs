//! The owned-offer registry of the reverse VPN (decision 0013 §3, §7, §8): which identity
//! owns which offered prefix, with overlap refusal, reserved prefixes and a hold time after
//! the owner goes offline. chisel-rs only; nothing here touches the wire.

use std::collections::HashMap;
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::discovery::Discovery;
use crate::mappings::{Ports, Proto};
use crate::policy::{Dest, Rule, parse_domain_claim, parse_ports, parse_proto};
use crate::prefix::Prefix;

/// One offered network: a prefix, and optionally the ports and protocol offered of it
/// (0013 §2). Written `NET[:PORTS][/PROTO]`, as the destination of a rule, or
/// `REAL=NET[:PORTS][/PROTO]` for a translated offer (§17).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    /// The range offered: what the server and consumers see.
    pub net: Prefix,
    /// The offering side's own range behind `net`, the same size and family (0013 §17);
    /// `None`: `net` is that range. Never on the wire.
    real: Option<Prefix>,
    /// `None`: every port.
    ports: Option<Ports>,
    /// `None`: both protocols.
    proto: Option<Proto>,
    /// Resolvers on the offering side, inside `net` (0013 §15.1); empty: the owner's OS resolver.
    resolvers: Vec<IpAddr>,
    /// DNS suffixes this offer answers for (0013 §15.1); empty: an IP-only offer.
    domains: Vec<String>,
    /// What the discovery relay carries for this offer (0013 §16); `None`: nothing.
    discovery: Option<Discovery>,
}

impl Offer {
    /// The offer with `resolvers` and `domains` (0013 §15.1).
    /// `resolvers` are written as the offering side knows them (§17.3).
    pub fn with_names(mut self, resolvers: Vec<IpAddr>, domains: Vec<String>) -> Offer {
        self.resolvers = resolvers.into_iter().map(|r| self.to_virtual(r)).collect();
        self.domains = domains;
        self
    }

    /// The offer asking the discovery relay to carry `discovery` (0013 §16.2).
    pub fn with_discovery(mut self, discovery: Discovery) -> Offer {
        self.discovery = Some(discovery);
        self
    }

    /// The offer without discovery.
    pub fn without_discovery(mut self) -> Offer {
        self.discovery = None;
        self
    }

    /// What the discovery relay carries for this offer.
    pub fn discovery(&self) -> Option<&Discovery> {
        self.discovery.as_ref()
    }

    /// Whether this offer stands for another range than the one offered.
    pub fn is_translated(&self) -> bool {
        self.real.is_some()
    }

    /// The range of the offering side that this offer stands for.
    pub fn real_net(&self) -> Prefix {
        self.real.unwrap_or(self.net)
    }

    /// The real address behind `ip`, an address of the offered range.
    pub fn to_real(&self, ip: IpAddr) -> IpAddr {
        translate(ip, &self.net, &self.real_net())
    }

    /// The offered address of the real address `ip`; `ip` itself when the offer holds none.
    pub fn to_virtual(&self, ip: IpAddr) -> IpAddr {
        translate(ip, &self.real_net(), &self.net)
    }

    /// This offer, standing for what `own`, an offer covering it, stands for.
    pub fn translated_as(mut self, own: &Offer) -> Offer {
        self.real = own
            .real
            .map(|_| Prefix::new(own.to_real(self.net.addr()), self.net.len()));
        self
    }

    /// The resolvers this offer names, as offered.
    pub fn resolvers(&self) -> &[IpAddr] {
        &self.resolvers
    }

    /// The suffixes this offer answers for.
    pub fn domains(&self) -> &[String] {
        &self.domains
    }

    /// Whether a flow to `port` over `proto` is inside what is offered.
    pub fn allows(&self, port: u16, proto: Proto) -> bool {
        self.ports.as_ref().is_none_or(|p| p.allows(port, true))
            && self.proto.is_none_or(|p| p == proto)
    }

    /// Whether `other` covers this offer: it lies wholly inside `other`'s network, and its
    /// ports and protocol are a subset of `other`'s.
    pub fn covered_by(&self, other: &Offer) -> bool {
        other.net.covers(&self.net)
            && self.ports_within(other.ports.as_ref())
            && self.proto_within(other.proto)
    }

    /// Whether `rule` authorises this offer: it lies wholly inside the rule's network, and
    /// its ports and protocol are a subset of the rule's (0013 §3). Internal blocks are
    /// authorised only by a rule that names a network, never by `*`.
    fn authorised_by(&self, rule: &Rule) -> bool {
        let net = match &rule.to {
            Dest::Net(net) => net.covers(&self.net),
            Dest::Any => !self.net.within_internal(),
            Dest::Host(_) => false,
        };
        net && self.ports_within(rule.ports.as_ref()) && self.proto_within(rule.proto)
    }

    /// Why this offer, with `resolvers` as written, cannot be translated (0013 §17).
    fn translatable(&self, resolvers: &[IpAddr]) -> Result<(), &'static str> {
        let Some(real) = self.real else {
            return Ok(());
        };
        if real.len() != self.net.len() || real.addr().is_ipv4() != self.net.addr().is_ipv4() {
            Err("both ranges must have the same size and family")
        } else if !resolvers.iter().all(|r| real.contains(*r)) {
            Err("a resolver is outside the real range")
        } else if self.discovery.is_some() {
            Err("discovery cannot be translated")
        } else {
            Ok(())
        }
    }

    /// Whether every port this offer carries is one of `limit`'s (`None`: all ports).
    fn ports_within(&self, limit: Option<&Ports>) -> bool {
        match (&self.ports, limit) {
            (_, None) => true,
            (None, Some(_)) => false,
            (Some(mine), Some(theirs)) => mine
                .ranges()
                .iter()
                .all(|&(a, b)| (a..=b).all(|port| theirs.allows(port, true))),
        }
    }

    /// Whether this offer's protocol is `limit` (`None`: both).
    fn proto_within(&self, limit: Option<Proto>) -> bool {
        match (self.proto, limit) {
            (_, None) => true,
            (None, Some(_)) => false,
            (Some(mine), Some(theirs)) => mine == theirs,
        }
    }
}

impl FromStr for Offer {
    type Err = String;

    fn from_str(s: &str) -> Result<Offer, String> {
        let invalid = |why: &str| format!("invalid offer {s:?}: {why}");
        // `NET[:PORTS][/PROTO]`, then `@RESOLVER[,..]`, `+DOMAIN[,..]` and `~DISCOVERY`, each
        // optional (0013 §15.1, §16.2).
        let (rest, discovery) = match s.trim().split_once('~') {
            Some((rest, text)) => (rest, Some(text)),
            None => (s.trim(), None),
        };
        let discovery = discovery
            .map(|text| text.parse::<Discovery>())
            .transpose()
            .map_err(|why| invalid(&why))?;
        let (rest, domains) = match rest.split_once('+') {
            Some((rest, list)) => (rest, Some(list)),
            None => (rest, None),
        };
        let (target, resolvers) = match rest.split_once('@') {
            Some((target, list)) => (target, Some(list)),
            None => (rest, None),
        };
        let (real, target) = match target.split_once('=') {
            Some((real, target)) => (Some(real.trim()), target),
            None => (None, target),
        };
        let real = real
            .map(Prefix::parse)
            .transpose()
            .map_err(|why| invalid(&why))?;
        let resolvers = resolvers
            .map(|list| parse_list(list, parse_resolver))
            .transpose()
            .map_err(|why| invalid(&why))?
            .unwrap_or_default();
        let domains = domains
            .map(|list| parse_list(list, parse_suffix))
            .transpose()
            .map_err(|why| invalid(&why))?
            .unwrap_or_default();
        match Rule::parse_target(target.trim()).map_err(|why| invalid(&why))? {
            (Dest::Net(net), ports, proto) => {
                let offer = Offer {
                    net,
                    real,
                    ports,
                    proto,
                    resolvers: Vec::new(),
                    domains: Vec::new(),
                    discovery,
                };
                offer.translatable(&resolvers).map_err(&invalid)?;
                Ok(offer.with_names(resolvers, domains))
            }
            (Dest::Any, ..) => Err(invalid("expected a network, not *")),
            (Dest::Host(_), ..) => Err(invalid("expected a network, not a host name")),
        }
    }
}

/// `ip` of `from`, as the address of `to` with the same host bits.
fn translate(ip: IpAddr, from: &Prefix, to: &Prefix) -> IpAddr {
    if from.contains(ip) {
        to.nth(from.host_number(ip))
    } else {
        ip
    }
}

/// Why a client's `offers` cannot stand together (0013 §17.2): where their offered ranges
/// share addresses, each of those must stand for one real address.
pub fn check_translations(offers: &[Offer]) -> Result<(), String> {
    for (i, a) in offers.iter().enumerate() {
        for b in &offers[i + 1..] {
            // Of two overlapping prefixes the narrower is what they share.
            let shared = if a.net.len() >= b.net.len() {
                a.net.addr()
            } else {
                b.net.addr()
            };
            if a.net.overlaps(&b.net) && a.to_real(shared) != b.to_real(shared) {
                return Err(format!(
                    "offers {a} and {b} give the same addresses two meanings"
                ));
            }
        }
    }
    Ok(())
}

/// Each comma-separated item of `list`, read by `parse`.
fn parse_list<T>(list: &str, parse: impl Fn(&str) -> Result<T, String>) -> Result<Vec<T>, String> {
    list.split(',').map(parse).collect()
}

fn parse_resolver(s: &str) -> Result<IpAddr, String> {
    s.parse()
        .map_err(|_| format!("resolver {s:?} is not an address"))
}

/// A DNS suffix an offer answers for: two or more labels, never a wildcard.
fn parse_suffix(s: &str) -> Result<String, String> {
    let claim = crate::policy::parse_domain_claim(s)?;
    match claim.strip_prefix("*.") {
        Some(_) => Err("an offer names a suffix, not a wildcard".into()),
        None => Ok(claim),
    }
}

impl fmt::Display for Offer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(real) = &self.real {
            write!(f, "{real}=")?;
        }
        write!(f, "{}", self.net)?;
        if let Some(ports) = &self.ports {
            write!(f, ":{ports}")?;
        }
        if let Some(proto) = self.proto {
            write!(f, "/{proto}")?;
        }
        let join = |list: &[String]| list.join(",");
        if !self.resolvers.is_empty() {
            let resolvers: Vec<String> = self
                .resolvers
                .iter()
                .map(|r| self.to_real(*r).to_string())
                .collect();
            write!(f, "@{}", join(&resolvers))?;
        }
        if !self.domains.is_empty() {
            write!(f, "+{}", join(&self.domains))?;
        }
        if let Some(discovery) = &self.discovery {
            write!(f, "~{discovery}")?;
        }
        Ok(())
    }
}

/// Why an offer was refused: the `Code` of the `vpn-offer@D` reply (0013 §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    NotAuthorised,
    Overlap,
    Invalid,
    /// A suffix outside the identity's `domains` (0013 §15.1).
    DomainNotAuthorised,
    /// A suffix equal to, or nested with, one another identity holds (0013 §15.1).
    DomainOverlap,
    /// A resolver outside the offer's network, or not one the rule names (0013 §15.1).
    ResolverOutsideOffer,
    /// Discovery the identity's rule does not allow (0013 §16.2).
    DiscoveryNotAuthorised,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::NotAuthorised => "not-authorised",
            Code::Overlap => "overlap",
            Code::Invalid => "invalid",
            Code::DomainNotAuthorised => "domain-not-authorised",
            Code::DomainOverlap => "domain-overlap",
            Code::ResolverOutsideOffer => "resolver-outside-offer",
            Code::DiscoveryNotAuthorised => "discovery-not-authorised",
        }
    }
}

/// A refused offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: Code,
    /// For the offerer: never names the other identity of an overlap.
    pub reason: String,
    /// The identity that owns the range, for the server's log alone.
    pub owner: Option<String>,
}

impl Refusal {
    fn new(code: Code, reason: &str) -> Refusal {
        Refusal {
            code,
            reason: reason.into(),
            owner: None,
        }
    }
}

/// Whether a rule's `domains` entry lets an identity claim `claimed` (a plain suffix): an
/// entry is that suffix alone, `*.x` is `x` and everything under it (0013 §15.1).
fn entry_covers(entry: &str, claimed: &str) -> bool {
    match entry.strip_prefix("*.") {
        Some(base) => within(claimed, base),
        None => entry == claimed,
    }
}

/// Whether `name` is `suffix` or lies under it, label by label.
fn within(name: &str, suffix: &str) -> bool {
    name == suffix
        || name
            .strip_suffix(suffix)
            .is_some_and(|head| head.ends_with('.'))
}

/// Two suffixes clash when they are equal or one lies under the other.
fn nested(a: &str, b: &str) -> bool {
    within(a, b) || within(b, a)
}

/// A name as compared: lower case, no trailing dot.
fn normal(name: &str) -> String {
    name.trim_end_matches('.').to_ascii_lowercase()
}

/// Why an offer's discovery is refused: some rule that authorises the offer must allow all of
/// it, never part of it (0013 §16.2).
fn discovery_refusal(offer: &Offer, rules: &[Rule]) -> Option<Refusal> {
    let asked = offer.discovery.as_ref()?;
    let allowed = rules
        .iter()
        .filter(|r| offer.authorised_by(r))
        .filter_map(|r| r.discovery.as_ref())
        .any(|rule| asked.within(rule));
    (!allowed).then(|| {
        Refusal::new(
            Code::DiscoveryNotAuthorised,
            "not authorised to relay this discovery",
        )
    })
}

/// Why an offer's resolvers are refused: each lies inside the offer, and inside the rules'
/// `resolvers` when they name some (0013 §15.1).
fn resolver_refusal(offer: &Offer, rules: &[&Rule]) -> Option<Refusal> {
    let named: Vec<IpAddr> = rules.iter().flat_map(|r| r.resolvers.clone()).collect();
    let allowed = |ip: &IpAddr| offer.net.contains(*ip) && (named.is_empty() || named.contains(ip));
    (!offer.resolvers.iter().all(allowed)).then(|| {
        Refusal::new(
            Code::ResolverOutsideOffer,
            "a resolver is outside the offered network or not one the server allows",
        )
    })
}

/// What the server knows about itself that an offer must not collide with.
#[derive(Debug, Clone, Default)]
pub struct Limits {
    /// The VPN address pool's prefixes (0007 §3).
    pub pool: Vec<Prefix>,
    /// The server's own addresses.
    pub local: Vec<IpAddr>,
}

impl Limits {
    fn invalid(&self, net: &Prefix) -> Option<&'static str> {
        if net.len() == 0 {
            Some("default routes are not offered")
        } else if net.addr().is_unspecified() || net.addr().is_multicast() {
            Some("unspecified and multicast ranges are not offered")
        } else if net.straddles_internal() {
            Some("the range includes loopback or link-local addresses it does not name")
        } else if self.pool.iter().any(|p| p.overlaps(net)) {
            Some("the range overlaps the VPN address pool")
        } else if self.local.iter().any(|ip| net.contains(*ip)) {
            Some("the range includes the server's own address")
        } else {
            None
        }
    }
}

/// The verdict on one `vpn-offer@D` request: every offer is judged on its own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Declared {
    pub accepted: Vec<Offer>,
    pub refused: Vec<(Offer, Refusal)>,
}

/// Why a flow the server opened is outside what this client offered (0013 §4, steps 2 to 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowRefusal {
    /// No accepted offer holds the address.
    NotOffered,
    /// A loopback, link-local or unspecified address that no offer names (crs-t6dx).
    InternalAddress,
    /// An offer holds the address, but not this port or protocol (crs-0q7l).
    PortProto,
    /// No accepted offer answers for this name (0013 §15.2).
    NameNotOffered,
}

impl fmt::Display for FlowRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            FlowRefusal::NotOffered => "not inside an accepted offer",
            FlowRefusal::InternalAddress => "an internal address no accepted offer names",
            FlowRefusal::PortProto => "the port or protocol is not offered",
            FlowRefusal::NameNotOffered => "no accepted offer answers for this name",
        })
    }
}

/// The checks of 0013 §4 an incoming flow passes before it is dialled: `dst` is inside an
/// accepted offer, an internal address only when an offer's prefix lies wholly inside its
/// block, and the port and protocol are the offer's. The client's own lists (§10) are not here.
/// The address to dial: `dst`, or the real one behind it in a translated offer (§17.2), which
/// the internal-address rule is judged on.
pub fn check_flow(
    offers: &[Offer],
    dst: SocketAddr,
    proto: Proto,
) -> Result<SocketAddr, FlowRefusal> {
    let held = offers
        .iter()
        .filter(|o| o.net.contains(dst.ip()))
        .map(|o| (o, o.to_real(dst.ip())));
    check_held(held, dst.port(), proto)
}

/// [`check_flow`] of the offers holding a flow's address, each with the real one.
fn check_held<'a>(
    held: impl Iterator<Item = (&'a Offer, IpAddr)>,
    port: u16,
    proto: Proto,
) -> Result<SocketAddr, FlowRefusal> {
    let mut refusal = FlowRefusal::NotOffered;
    for (offer, ip) in held {
        if !offer.real_net().reaches(ip) {
            if refusal == FlowRefusal::NotOffered {
                refusal = FlowRefusal::InternalAddress;
            }
        } else if offer.allows(port, proto) {
            return Ok(SocketAddr::new(ip, port));
        } else {
            refusal = FlowRefusal::PortProto;
        }
    }
    Err(refusal)
}

/// The accepted offer that answers for `name` (0013 §15.2): the one whose suffix is the
/// longest that matches it. A name outside every accepted offer's domains is never resolved.
pub fn check_name<'a>(offers: &'a [Offer], name: &str) -> Result<&'a Offer, FlowRefusal> {
    let name = normal(name);
    offers
        .iter()
        .filter_map(|o| {
            let longest = o
                .domains
                .iter()
                .filter(|d| within(&name, d))
                .map(String::len);
            Some((longest.max()?, o))
        })
        .max_by_key(|(len, _)| *len)
        .map(|(_, o)| o)
        .ok_or(FlowRefusal::NameNotOffered)
}

/// The addresses of `addrs`, real ones as a name resolves to, that a flow to `port` over
/// `proto` may dial: each must pass the checks of [`check_flow`] on the offers' real ranges,
/// so an answer outside the accepted offers is discarded (the DNS-rebinding defence of 0013
/// §15.2). Order is the resolver's.
pub fn screen_resolved(
    offers: &[Offer],
    addrs: &[IpAddr],
    port: u16,
    proto: Proto,
) -> Vec<SocketAddr> {
    addrs
        .iter()
        .filter_map(|&ip| {
            let held = offers.iter().filter(|o| o.real_net().contains(ip));
            check_held(held.map(|o| (o, ip)), port, proto).ok()
        })
        .collect()
}

/// One offer on the wire (0013 §2): `{"Net":"192.168.1.0/24","Ports":"22,443","Proto":"tcp"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireOffer {
    #[serde(rename = "Net")]
    pub net: Prefix,
    #[serde(rename = "Ports", default, skip_serializing_if = "Option::is_none")]
    pub ports: Option<String>,
    #[serde(rename = "Proto", default, skip_serializing_if = "Option::is_none")]
    pub proto: Option<String>,
    #[serde(rename = "Resolvers", default, skip_serializing_if = "Vec::is_empty")]
    pub resolvers: Vec<IpAddr>,
    #[serde(rename = "Domains", default, skip_serializing_if = "Vec::is_empty")]
    pub domains: Vec<String>,
    #[serde(rename = "Discovery", default, skip_serializing_if = "Option::is_none")]
    pub discovery: Option<Discovery>,
}

impl Offer {
    /// The offer as sent in a `vpn-offer@D` request.
    pub fn to_wire(&self) -> WireOffer {
        WireOffer {
            net: self.net,
            ports: self.ports.as_ref().map(ToString::to_string),
            proto: self.proto.map(|p| p.to_string()),
            resolvers: self.resolvers.clone(),
            domains: self.domains.clone(),
            discovery: self.discovery.clone(),
        }
    }

    /// An offer from the wire; `Err` says what is invalid about it.
    pub fn from_wire(wire: &WireOffer) -> Result<Offer, String> {
        Ok(Offer {
            net: wire.net,
            real: None,
            ports: wire.ports.as_deref().map(parse_ports).transpose()?,
            proto: wire.proto.as_deref().map(parse_proto).transpose()?,
            resolvers: wire.resolvers.clone(),
            domains: wire.domains.clone(),
            discovery: wire.discovery.clone().map(Discovery::checked).transpose()?,
        })
    }
}

/// The `vpn-offer@D` request (0013 §2): the whole set of offers, replacing any earlier one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfferRequest {
    #[serde(rename = "Offers")]
    pub offers: Vec<WireOffer>,
}

/// One refused offer in the reply: the offer, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusedOffer {
    #[serde(flatten)]
    pub offer: WireOffer,
    #[serde(rename = "Code")]
    pub code: String,
    #[serde(rename = "Reason")]
    pub reason: String,
}

/// The `vpn-offer@D` reply: each offer judged on its own, so a partial success is a success.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfferReply {
    #[serde(rename = "Accepted")]
    pub accepted: Vec<WireOffer>,
    #[serde(rename = "Refused")]
    pub refused: Vec<RefusedOffer>,
}

impl OfferReply {
    /// The reply for `declared`; an overlap never names the other identity.
    pub fn from_declared(declared: &Declared) -> OfferReply {
        OfferReply {
            accepted: declared.accepted.iter().map(Offer::to_wire).collect(),
            refused: declared
                .refused
                .iter()
                .map(|(offer, refusal)| RefusedOffer {
                    offer: offer.to_wire(),
                    code: refusal.code.as_str().into(),
                    reason: refusal.reason.clone(),
                })
                .collect(),
        }
    }
}

/// Where a destination goes (0013 §6, §8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// Inside an offer whose owner is connected: the flow goes to that client.
    Owned { owner: String, offer: Offer },
    /// Inside an offer whose owner is gone, within the hold time: it fails at once.
    Offline { owner: String },
    /// Inside a prefix some identity may offer, but owned by nobody: it fails at once, and
    /// is never sent to the server's own egress.
    Reserved,
    /// Not offered: an ordinary flow.
    Unoffered,
}

#[derive(Debug)]
struct Claim {
    owner: String,
    offer: Offer,
}

/// Who owns which offered prefix.
#[derive(Debug)]
pub struct Registry {
    hold: Duration,
    reserved: Vec<Prefix>,
    claims: Vec<Claim>,
    /// Live sessions per identity.
    sessions: HashMap<String, u32>,
    /// When an owner's last session ended; its claims are released a hold later.
    offline_since: HashMap<String, Instant>,
}

impl Registry {
    /// A registry whose claims outlive their owner's last session by `hold`.
    pub fn new(hold: Duration) -> Registry {
        Registry {
            hold,
            reserved: Vec::new(),
            claims: Vec::new(),
            sessions: HashMap::new(),
            offline_since: HashMap::new(),
        }
    }

    /// The prefixes any identity's `offer` rule authorises, replaced on every reload.
    pub fn set_reserved(&mut self, reserved: Vec<Prefix>) {
        self.reserved = reserved;
    }

    /// A session of `identity` started.
    pub fn connect(&mut self, identity: &str, _now: Instant) {
        *self.sessions.entry(identity.into()).or_default() += 1;
        self.offline_since.remove(identity);
    }

    /// A session of `identity` ended; when it was the last, its claims are held from `now`.
    pub fn disconnect(&mut self, identity: &str, now: Instant) {
        let Some(count) = self.sessions.get_mut(identity) else {
            return;
        };
        *count -= 1;
        if *count == 0 {
            self.sessions.remove(identity);
            self.offline_since.insert(identity.into(), now);
        }
    }

    /// Whether `owner`'s claims still stand at `now`.
    fn held(&self, owner: &str, now: Instant) -> bool {
        self.offline_since
            .get(owner)
            .is_none_or(|since| now.saturating_duration_since(*since) < self.hold)
    }

    /// Drop the claims whose owner went offline a hold ago.
    fn release(&mut self, now: Instant) {
        let gone: Vec<String> = self
            .offline_since
            .iter()
            .filter(|(_, since)| now.saturating_duration_since(**since) >= self.hold)
            .map(|(owner, _)| owner.clone())
            .collect();
        for owner in gone {
            self.offline_since.remove(&owner);
            self.claims.retain(|c| c.owner != owner);
        }
    }

    /// Replace `identity`'s offers by `offers` (0013 §2): each is checked against what
    /// `authorised` (its `offer` rules) allows and `limits`, then against the other
    /// identities' claims, and the first claimant keeps an overlapping range. An identity's
    /// own offers merge. Its previous claims are released first, so a reconnecting owner
    /// retakes its offers without a refusal.
    pub fn declare(
        &mut self,
        identity: &str,
        offers: Vec<Offer>,
        authorised: &[Rule],
        limits: &Limits,
        now: Instant,
    ) -> Declared {
        self.release(now);
        self.claims.retain(|c| c.owner != identity);
        let mut declared = Declared::default();
        for mut offer in offers {
            offer
                .domains
                .iter_mut()
                .for_each(|d| d.make_ascii_lowercase());
            let refusal = if let Some(why) = limits.invalid(&offer.net) {
                Some(Refusal::new(Code::Invalid, why))
            } else if !authorised.iter().any(|r| offer.authorised_by(r)) {
                Some(Refusal::new(
                    Code::NotAuthorised,
                    "not authorised to offer this network",
                ))
            } else {
                self.claims
                    .iter()
                    .find(|c| c.owner != identity && c.offer.net.overlaps(&offer.net))
                    .map(|c| Refusal {
                        code: Code::Overlap,
                        reason: "overlaps an offer by another identity".into(),
                        owner: Some(c.owner.clone()),
                    })
            };
            match refusal {
                Some(refusal) => declared.refused.push((offer, refusal)),
                None => {
                    let mut offer = offer;
                    if let Some(refusal) = self.name_refusal(identity, &offer, authorised) {
                        // Refused names do not refuse the prefix: it is accepted IP-only.
                        declared.refused.push((offer.clone(), refusal));
                        offer = offer.with_names(Vec::new(), Vec::new());
                    }
                    if let Some(refusal) = discovery_refusal(&offer, authorised) {
                        // Likewise discovery: the prefix is accepted without it (0013 §16.2).
                        declared.refused.push((offer.clone(), refusal));
                        offer.discovery = None;
                    }
                    declared.accepted.push(offer.clone());
                    self.claims.push(Claim {
                        owner: identity.into(),
                        offer,
                    });
                }
            }
        }
        declared
    }

    /// Why `offer`'s resolvers and suffixes are refused, if they are (0013 §15.1).
    fn name_refusal(&self, identity: &str, offer: &Offer, authorised: &[Rule]) -> Option<Refusal> {
        let rules: Vec<&Rule> = authorised
            .iter()
            .filter(|r| offer.authorised_by(r))
            .collect();
        resolver_refusal(offer, &rules).or_else(|| {
            offer
                .domains
                .iter()
                .find_map(|domain| self.domain_refusal(identity, domain, &rules))
        })
    }

    /// Why `identity` may not claim the plain suffix `domain`: it is no suffix, no rule lets
    /// the identity claim it, or another identity holds it, equal or nested.
    fn domain_refusal(&self, identity: &str, domain: &str, rules: &[&Rule]) -> Option<Refusal> {
        // A claim is a plain suffix: the wildcard form belongs to the rule's entries.
        if parse_domain_claim(domain).is_err() || domain.starts_with("*.") {
            return Some(Refusal::new(
                Code::Invalid,
                "not a DNS suffix of two or more labels",
            ));
        }
        if !rules
            .iter()
            .any(|r| r.domains.iter().any(|e| entry_covers(e, domain)))
        {
            return Some(Refusal::new(
                Code::DomainNotAuthorised,
                "not authorised to claim this domain",
            ));
        }
        self.claims
            .iter()
            .find(|c| c.owner != identity && c.offer.domains.iter().any(|d| nested(d, domain)))
            .map(|c| Refusal {
                code: Code::DomainOverlap,
                reason: "overlaps a domain claimed by another identity".into(),
                owner: Some(c.owner.clone()),
            })
    }

    /// Every offered network and the identity that owns it.
    pub fn claimed(&self) -> impl Iterator<Item = (&str, Prefix)> {
        self.claims.iter().map(|c| (c.owner.as_str(), c.offer.net))
    }

    /// The offers `identity` holds, as accepted.
    pub fn offers_of(&self, identity: &str) -> Vec<Offer> {
        self.claims
            .iter()
            .filter(|c| c.owner == identity)
            .map(|c| c.offer.clone())
            .collect()
    }

    /// Where a flow to the name `name` goes at `now` (0013 §15.2): the owner of the offer with
    /// the longest suffix matching it, else unoffered (never the server's own egress).
    pub fn route_name(&self, name: &str, now: Instant) -> Route {
        let name = normal(name);
        let claim = self
            .claims
            .iter()
            .filter(|c| self.held(&c.owner, now))
            .filter_map(|c| {
                let longest = c
                    .offer
                    .domains
                    .iter()
                    .filter(|d| within(&name, d))
                    .map(String::len)
                    .max()?;
                Some((longest, c))
            })
            .max_by_key(|(len, _)| *len)
            .map(|(_, c)| c);
        match claim {
            Some(c) => self.owner_route(c),
            None => Route::Unoffered,
        }
    }

    /// The route to `claim`'s owner: owned when it is connected or not yet offline.
    fn owner_route(&self, c: &Claim) -> Route {
        if self.sessions.contains_key(&c.owner) || !self.offline_since.contains_key(&c.owner) {
            Route::Owned {
                owner: c.owner.clone(),
                offer: c.offer.clone(),
            }
        } else {
            Route::Offline {
                owner: c.owner.clone(),
            }
        }
    }

    /// Where a flow to `ip` goes at `now`: the owner of the narrowest offer holding it,
    /// else reserved, else unoffered.
    pub fn route(&self, ip: IpAddr, now: Instant) -> Route {
        let owner = self
            .claims
            .iter()
            .filter(|c| c.offer.net.contains(ip) && self.held(&c.owner, now))
            .max_by_key(|c| c.offer.net.len());
        match owner {
            Some(c) => self.owner_route(c),
            None if self.reserved.iter().any(|r| r.contains(ip)) => Route::Reserved,
            None => Route::Unoffered,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::Rule;
    use crate::prefix::Prefix;
    use std::net::IpAddr;
    use std::time::{Duration, Instant};

    const HOLD: Duration = Duration::from_secs(600);

    fn offer(s: &str) -> Offer {
        s.parse().unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    fn offers(list: &[&str]) -> Vec<Offer> {
        list.iter().map(|s| offer(s)).collect()
    }

    fn rules(list: &[&str]) -> Vec<Rule> {
        list.iter().map(|s| s.parse().unwrap()).collect()
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn net(s: &str) -> Prefix {
        s.parse().unwrap()
    }

    fn limits() -> Limits {
        Limits {
            pool: vec![net("100.64.0.0/10"), net("fd00:64::/48")],
            local: vec![ip("203.0.113.7")],
        }
    }

    /// A registry whose identities `office` and `home` are connected, and who may offer
    /// what `authorised` says.
    fn declare(
        reg: &mut Registry,
        who: &str,
        list: &[&str],
        authorised: &[&str],
        now: Instant,
    ) -> Declared {
        reg.declare(who, offers(list), &rules(authorised), &limits(), now)
    }

    fn accepted(d: &Declared) -> Vec<String> {
        d.accepted.iter().map(|o| o.to_string()).collect()
    }

    fn refused(d: &Declared) -> Vec<(String, &'static str)> {
        d.refused
            .iter()
            .map(|(o, r)| (o.to_string(), r.code.as_str()))
            .collect()
    }

    fn dst(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    /// 0013 §4 steps 2 to 4, in that order: inside an accepted offer, the internal-address
    /// rule, then ports and protocol.
    #[test]
    fn an_incoming_flow_must_be_inside_an_accepted_offer() {
        let accepted = offers(&["192.168.1.0/24:22,443/tcp", "10.9.0.0/16"]);
        let check = |d: &str, p| check_flow(&accepted, dst(d), p).map(drop);
        assert_eq!(check("192.168.1.5:22", Proto::Tcp), Ok(()));
        assert_eq!(check("10.9.4.4:53", Proto::Udp), Ok(()));
        assert_eq!(
            check("8.8.8.8:53", Proto::Udp),
            Err(FlowRefusal::NotOffered)
        );
        assert_eq!(
            check("192.168.2.5:22", Proto::Tcp),
            Err(FlowRefusal::NotOffered)
        );
        assert_eq!(
            check("192.168.1.5:80", Proto::Tcp),
            Err(FlowRefusal::PortProto)
        );
        assert_eq!(
            check("192.168.1.5:22", Proto::Udp),
            Err(FlowRefusal::PortProto)
        );
        assert_eq!(check("1.1.1.1:1", Proto::Tcp), Err(FlowRefusal::NotOffered));
        assert_eq!(
            check_flow(&[], dst("10.9.4.4:53"), Proto::Udp).map(drop),
            Err(FlowRefusal::NotOffered)
        );
    }

    /// crs-t6dx: an offer of a wide network never reaches loopback or link-local; one that
    /// names the block does, for that address alone.
    #[test]
    fn an_incoming_flow_reaches_an_internal_address_only_when_an_offer_names_its_block() {
        let wide = offers(&["0.0.0.0/1", "169.254.0.0/15", "::/1", "fe80::/9"]);
        for d in [
            "127.0.0.1:80",
            "169.254.169.254:80",
            "[::1]:80",
            "[fe80::1]:80",
        ] {
            assert_eq!(
                check_flow(&wide, dst(d), Proto::Tcp).map(drop),
                Err(FlowRefusal::InternalAddress),
                "{d}"
            );
        }
        let named = offers(&["127.0.0.1/32:8080/tcp"]);
        assert_eq!(
            check_flow(&named, dst("127.0.0.1:8080"), Proto::Tcp).map(drop),
            Ok(())
        );
        assert_eq!(
            check_flow(&named, dst("127.0.0.1:9090"), Proto::Tcp).map(drop),
            Err(FlowRefusal::PortProto)
        );
        assert_eq!(
            check_flow(&named, dst("127.0.0.2:8080"), Proto::Tcp).map(drop),
            Err(FlowRefusal::NotOffered)
        );
    }

    /// 0013 §17: `REAL=VIRTUAL` offers the virtual range. Nothing but the offering client
    /// sees the real one.
    #[test]
    fn a_translated_offer_puts_only_the_virtual_range_on_the_wire() {
        let o = offer("192.168.1.0/24=10.201.1.0/24:22/tcp@192.168.1.1+home.lan");
        assert_eq!(
            o.to_string(),
            "192.168.1.0/24=10.201.1.0/24:22/tcp@192.168.1.1+home.lan"
        );
        let wire = o.to_wire();
        assert_eq!(wire.net, "10.201.1.0/24".parse().unwrap());
        assert_eq!(wire.resolvers, [ip("10.201.1.1")]);
        assert_eq!(
            Offer::from_wire(&wire).unwrap().to_string(),
            "10.201.1.0/24:22/tcp@10.201.1.1+home.lan"
        );
        let json = serde_json::to_string(&wire).unwrap();
        assert!(!json.contains("192.168"), "{json}");
    }

    #[test]
    fn a_translation_keeps_the_size_and_family_and_carries_no_discovery() {
        for bad in [
            "192.168.1.0/24=10.201.1.0/25",
            "192.168.1.0/24=fd00::/24",
            "192.168.1.0/24=*",
            "192.168.1.5/24=10.201.1.0/24",
            "192.168.1.0/24=10.201.1.0/24@192.168.2.1+home.lan",
            "192.168.1.0/24=10.201.1.0/24~mdns",
        ] {
            assert!(bad.parse::<Offer>().is_err(), "{bad}");
        }
        assert!("fd00:1::/64=fd00:2::/64".parse::<Offer>().is_ok());
    }

    /// 0013 §17.2: the address dialled is the real one with the same host bits, and the
    /// internal-address rule is judged on it.
    #[test]
    fn a_flow_into_a_translated_offer_dials_the_real_address() {
        let accepted = offers(&["192.168.1.0/24=10.201.1.0/24:22/tcp", "10.9.0.0/16"]);
        let check = |d: &str| check_flow(&accepted, dst(d), Proto::Tcp);
        assert_eq!(check("10.201.1.77:22"), Ok(dst("192.168.1.77:22")));
        assert_eq!(check("10.9.4.4:80"), Ok(dst("10.9.4.4:80")));
        assert_eq!(
            check("192.168.1.77:22"),
            Err(FlowRefusal::NotOffered),
            "the real address is not what is offered"
        );
        assert_eq!(check("10.201.1.77:80"), Err(FlowRefusal::PortProto));

        let loopback = offers(&["127.0.0.1/32=10.201.1.1/32"]);
        assert_eq!(
            check_flow(&loopback, dst("10.201.1.1:80"), Proto::Tcp),
            Ok(dst("127.0.0.1:80")),
            "the offer names the loopback host"
        );
        let wide = offers(&["0.0.0.0/1=128.0.0.0/1"]);
        assert_eq!(
            check_flow(&wide, dst("255.0.0.1:80"), Proto::Tcp),
            Err(FlowRefusal::InternalAddress),
            "it stands for 127.0.0.1, which a wide range does not name"
        );
    }

    /// 0013 §17.3: a name resolves to real addresses, so those are screened against the real
    /// ranges and dialled as they are.
    #[test]
    fn resolved_names_are_screened_against_the_real_ranges() {
        let accepted = offers(&["192.168.1.0/24=10.201.1.0/24"]);
        let found = [ip("10.201.1.5"), ip("192.168.1.5")];
        assert_eq!(
            screen_resolved(&accepted, &found, 22, Proto::Tcp),
            [dst("192.168.1.5:22")]
        );
    }

    /// 0013 §17.2: one virtual address stands for one real address.
    #[test]
    fn one_virtual_address_never_stands_for_two_real_ones() {
        for ok in [
            &[
                "192.168.1.0/24=10.201.1.0/24:22",
                "192.168.1.0/24=10.201.1.0/24:80",
            ][..],
            &[
                "192.168.1.0/24=10.201.1.0/24",
                "192.168.1.0/24=10.201.2.0/24",
            ],
            &[
                "192.168.0.0/16=10.201.0.0/16",
                "192.168.7.0/24=10.201.7.0/24",
            ],
            &["10.9.0.0/16", "10.9.1.0/24"],
        ] {
            assert_eq!(check_translations(&offers(ok)), Ok(()), "{ok:?}");
        }
        for bad in [
            &[
                "192.168.1.0/24=10.201.1.0/24",
                "172.16.1.0/24=10.201.1.0/24",
            ][..],
            &["192.168.1.0/24=10.201.1.0/24", "10.201.1.0/24"],
            &[
                "192.168.0.0/16=10.201.0.0/16",
                "192.168.8.0/24=10.201.7.0/24",
            ],
        ] {
            let err = check_translations(&offers(bad)).unwrap_err();
            assert!(err.contains("10.201"), "{err}");
        }
    }

    /// A client keeps only what the server accepted of what it offered: an entry is covered
    /// when it lies inside an offer of the client's, ports and protocol included.
    #[test]
    fn an_offer_is_covered_only_by_a_wider_one() {
        let mine = offer("192.168.1.0/24:22,443/tcp");
        for covered in [
            "192.168.1.0/24:22/tcp",
            "192.168.1.0/25:443/tcp",
            "192.168.1.0/24:22,443/tcp",
        ] {
            assert!(offer(covered).covered_by(&mine), "{covered}");
        }
        for not in [
            "127.0.0.0/8",
            "10.0.0.0/8",
            "192.168.0.0/16:22/tcp",
            "192.168.1.0/24",
            "192.168.1.0/24:22/udp",
            "192.168.1.0/24:80/tcp",
        ] {
            assert!(!offer(not).covered_by(&mine), "{not}");
        }
        assert!(offer("10.9.1.0/24:22").covered_by(&offer("10.9.0.0/16")));
    }

    #[test]
    fn a_flow_refusal_reads_as_its_reason() {
        assert_eq!(
            FlowRefusal::NotOffered.to_string(),
            "not inside an accepted offer"
        );
        assert_eq!(
            FlowRefusal::InternalAddress.to_string(),
            "an internal address no accepted offer names"
        );
        assert_eq!(
            FlowRefusal::PortProto.to_string(),
            "the port or protocol is not offered"
        );
    }

    /// 0013 §2: the request and reply are the JSON of the decision, and the reply never names
    /// the identity that owns an overlapping range.
    #[test]
    fn the_offer_request_and_reply_are_the_wire_json() {
        let request: OfferRequest = serde_json::from_str(
            r#"{"Offers":[{"Net":"192.168.1.0/24","Ports":"22,443","Proto":"tcp"},{"Net":"10.9.0.0/16"}]}"#,
        )
        .unwrap();
        let parsed: Vec<Offer> = request
            .offers
            .iter()
            .map(|w| Offer::from_wire(w).unwrap())
            .collect();
        assert_eq!(
            parsed,
            offers(&["192.168.1.0/24:22,443/tcp", "10.9.0.0/16"])
        );
        assert_eq!(
            serde_json::to_value(OfferRequest {
                offers: parsed.iter().map(Offer::to_wire).collect()
            })
            .unwrap(),
            serde_json::to_value(&request).unwrap()
        );
        let mut reg = Registry::new(HOLD);
        let now = Instant::now();
        reg.connect("a", now);
        reg.connect("b", now);
        declare(&mut reg, "a", &["10.9.0.0/16"], &["10.0.0.0/8"], now);
        let d = declare(
            &mut reg,
            "b",
            &["10.9.1.0/24", "10.1.0.0/16:80/tcp"],
            &["10.0.0.0/8"],
            now,
        );
        assert_eq!(
            serde_json::to_value(OfferReply::from_declared(&d)).unwrap(),
            serde_json::json!({
                "Accepted": [{"Net": "10.1.0.0/16", "Ports": "80", "Proto": "tcp"}],
                "Refused": [{
                    "Net": "10.9.1.0/24",
                    "Code": "overlap",
                    "Reason": "overlaps an offer by another identity"
                }]
            })
        );
    }

    #[test]
    fn a_wire_offer_with_bad_ports_or_protocol_is_invalid() {
        let wire = |ports: Option<&str>, proto: Option<&str>| WireOffer {
            net: net("10.0.0.0/8"),
            ports: ports.map(Into::into),
            proto: proto.map(Into::into),
            resolvers: Vec::new(),
            domains: Vec::new(),
            discovery: None,
        };
        assert!(Offer::from_wire(&wire(Some("0"), None)).is_err());
        assert!(Offer::from_wire(&wire(Some("22,"), None)).is_err());
        assert!(Offer::from_wire(&wire(None, Some("icmp"))).is_err());
        assert_eq!(
            Offer::from_wire(&wire(Some("22"), Some("udp"))).unwrap(),
            offer("10.0.0.0/8:22/udp")
        );
    }

    /// 0013 §2: `NET[:PORTS][/PROTO]`, a canonical prefix, no source.
    #[test]
    fn an_offer_reads_as_a_rule_destination() {
        assert_eq!(offer("192.168.1.0/24").to_string(), "192.168.1.0/24");
        assert_eq!(
            offer("192.168.1.0/24:22,443/tcp").to_string(),
            "192.168.1.0/24:22,443/tcp"
        );
        assert_eq!(offer("10.*"), offer("10.0.0.0/8"));
        for bad in ["*", "ops -> 10.0.0.0/8", "example.com", "10.0.0.1/8"] {
            assert!(bad.parse::<Offer>().is_err(), "{bad}");
        }
    }

    #[test]
    fn an_offer_allows_its_ports_and_protocol() {
        let o = offer("192.168.1.0/24:22,443/tcp");
        assert!(o.allows(22, Proto::Tcp) && o.allows(443, Proto::Tcp));
        assert!(!o.allows(22, Proto::Udp) && !o.allows(80, Proto::Tcp));
        let all = offer("10.0.0.0/8");
        assert!(all.allows(1, Proto::Udp) && all.allows(65535, Proto::Tcp));
    }

    /// §3: accepted only wholly inside one `offer` rule, with ports and protocol a subset.
    #[test]
    fn an_offer_must_lie_inside_an_authorising_rule() {
        let mut reg = Registry::new(HOLD);
        let now = Instant::now();
        reg.connect("office", now);
        let rules_ = ["192.168.1.0/24:22,443,3389/tcp", "10.9.0.0/16"];
        let d = declare(
            &mut reg,
            "office",
            &[
                "192.168.1.0/24:22/tcp",
                "192.168.1.0/25",
                "192.168.1.0/24:22/udp",
                "192.168.1.0/24:22,80/tcp",
                "192.168.0.0/16",
                "10.9.1.0/24:443",
                "172.16.0.0/12",
            ],
            &rules_,
            now,
        );
        assert_eq!(accepted(&d), ["192.168.1.0/24:22/tcp", "10.9.1.0/24:443"]);
        assert_eq!(
            refused(&d),
            [
                ("192.168.1.0/25".to_owned(), "not-authorised"),
                ("192.168.1.0/24:22/udp".to_owned(), "not-authorised"),
                ("192.168.1.0/24:22,80/tcp".to_owned(), "not-authorised"),
                ("192.168.0.0/16".to_owned(), "not-authorised"),
                ("172.16.0.0/12".to_owned(), "not-authorised"),
            ]
        );
        let none = declare(&mut reg, "office", &["10.9.0.0/16"], &[], now);
        assert_eq!(
            refused(&none),
            [("10.9.0.0/16".to_owned(), "not-authorised")]
        );
    }

    /// §3 `invalid`: default routes, the pool, the server's own address, unspecified and
    /// multicast ranges, and internal blocks unless the whole offer lies inside one.
    #[test]
    fn some_offers_are_invalid_even_when_authorised() {
        let mut reg = Registry::new(HOLD);
        let now = Instant::now();
        reg.connect("office", now);
        let d = declare(
            &mut reg,
            "office",
            &[
                "0.0.0.0/0",
                "::/0",
                "100.64.5.0/24",
                "100.0.0.0/8",
                "fd00:64::/64",
                "203.0.113.7/32",
                "224.0.0.0/4",
                "ff02::/16",
                "0.0.0.0/32",
                "126.0.0.0/7",
                "169.254.0.0/15",
                "192.168.1.0/24",
            ],
            &["*"],
            now,
        );
        assert_eq!(accepted(&d), ["192.168.1.0/24"]);
        assert!(
            d.refused.iter().all(|(_, r)| r.code == Code::Invalid),
            "{:?}",
            d.refused
        );
        assert_eq!(d.refused.len(), 11);
        // Loopback and metadata are offerable when a rule names them, wholly inside the block.
        let named = declare(
            &mut reg,
            "office",
            &["127.0.0.1/32:8080/tcp", "169.254.169.254/32"],
            &["127.0.0.1/32:8080/tcp", "169.254.169.254/32"],
            now,
        );
        assert_eq!(
            accepted(&named),
            ["127.0.0.1/32:8080/tcp", "169.254.169.254/32"]
        );
        let broad = declare(&mut reg, "office", &["126.0.0.0/7"], &["126.0.0.0/7"], now);
        assert_eq!(refused(&broad), [("126.0.0.0/7".to_owned(), "invalid")]);
    }

    /// §7: the second claimant of an overlapping prefix is refused, and the refusal
    /// carries the owner for the server log but not for the offerer's reason.
    #[test]
    fn overlap_is_refused_to_the_second_claimant() {
        let mut reg = Registry::new(HOLD);
        let now = Instant::now();
        reg.connect("office", now);
        reg.connect("home", now);
        let first = declare(
            &mut reg,
            "office",
            &["192.168.1.0/24", "10.9.0.0/16"],
            &["*"],
            now,
        );
        assert_eq!(accepted(&first), ["192.168.1.0/24", "10.9.0.0/16"]);
        for (claim, why) in [
            ("192.168.1.0/24", "equal"),
            ("192.168.1.0/25", "contained"),
            ("192.168.0.0/16", "containing"),
            ("10.9.4.0/24:22", "contained, other ports"),
        ] {
            let d = declare(&mut reg, "home", &[claim, "172.20.0.0/16"], &["*"], now);
            assert_eq!(refused(&d), [(claim.to_owned(), "overlap")], "{why}");
            assert_eq!(
                accepted(&d),
                ["172.20.0.0/16"],
                "{why}: its other offers are unaffected"
            );
            let (_, refusal) = &d.refused[0];
            assert_eq!(refusal.owner.as_deref(), Some("office"));
            assert!(!refusal.reason.contains("office"), "{}", refusal.reason);
            assert_eq!(refusal.reason, "overlaps an offer by another identity");
        }
        assert_eq!(
            reg.route(ip("192.168.1.5"), now),
            Route::Owned {
                owner: "office".into(),
                offer: offer("192.168.1.0/24")
            }
        );
        // IPv4 and IPv6 are separate spaces.
        let v6 = declare(&mut reg, "home", &["fd12::/16"], &["*"], now);
        assert_eq!(accepted(&v6), ["fd12::/16"]);
    }

    /// An identity's own offers merge, and its later request replaces its earlier one.
    #[test]
    fn an_identitys_offers_merge_and_are_replaced_by_its_next_request() {
        let mut reg = Registry::new(HOLD);
        let now = Instant::now();
        reg.connect("office", now);
        let d = declare(
            &mut reg,
            "office",
            &["10.0.0.0/8", "10.1.0.0/16:22"],
            &["*"],
            now,
        );
        assert_eq!(accepted(&d).len(), 2);
        assert!(d.refused.is_empty());
        let d = declare(&mut reg, "office", &["10.1.0.0/16:22"], &["*"], now);
        assert_eq!(accepted(&d), ["10.1.0.0/16:22"]);
        assert_eq!(
            reg.route(ip("10.2.0.1"), now),
            Route::Unoffered,
            "the first set was released"
        );
        reg.connect("home", now);
        let home = declare(&mut reg, "home", &["10.2.0.0/16"], &["*"], now);
        assert_eq!(accepted(&home), ["10.2.0.0/16"]);
    }

    /// §8: every destination any identity's `offer` rule authorises is reserved: unowned,
    /// it fails at once and is never sent to the server's own egress.
    #[test]
    fn reserved_prefixes_are_never_unoffered() {
        let mut reg = Registry::new(HOLD);
        let now = Instant::now();
        assert_eq!(reg.route(ip("192.168.1.5"), now), Route::Unoffered);
        reg.set_reserved(vec![net("192.168.1.0/24"), net("fd12::/16")]);
        assert_eq!(reg.route(ip("192.168.1.5"), now), Route::Reserved);
        assert_eq!(reg.route(ip("fd12::5"), now), Route::Reserved);
        assert_eq!(reg.route(ip("192.168.2.5"), now), Route::Unoffered);
        reg.connect("office", now);
        declare(
            &mut reg,
            "office",
            &["192.168.1.0/25"],
            &["192.168.1.0/24"],
            now,
        );
        assert_eq!(
            reg.route(ip("192.168.1.5"), now),
            Route::Owned {
                owner: "office".into(),
                offer: offer("192.168.1.0/25")
            }
        );
        assert_eq!(
            reg.route(ip("192.168.1.200"), now),
            Route::Reserved,
            "the rest stays reserved"
        );
    }

    /// §8: ownership outlives the last session for the hold time; flows fail at once
    /// meanwhile; the claim is then released.
    #[test]
    fn ownership_is_held_while_the_owner_is_offline() {
        let mut reg = Registry::new(HOLD);
        let t0 = Instant::now();
        reg.set_reserved(vec![net("192.168.1.0/24")]);
        reg.connect("office", t0);
        declare(
            &mut reg,
            "office",
            &["192.168.1.0/24"],
            &["192.168.1.0/24"],
            t0,
        );
        reg.connect("office", t0);
        reg.disconnect("office", t0 + Duration::from_secs(1));
        let owned = Route::Owned {
            owner: "office".into(),
            offer: offer("192.168.1.0/24"),
        };
        assert_eq!(
            reg.route(ip("192.168.1.5"), t0 + Duration::from_secs(2)),
            owned,
            "one session left"
        );
        let gone = t0 + Duration::from_secs(10);
        reg.disconnect("office", gone);
        assert_eq!(
            reg.route(ip("192.168.1.5"), gone),
            Route::Offline {
                owner: "office".into()
            }
        );
        reg.connect("home", gone);
        let blocked = declare(
            &mut reg,
            "home",
            &["192.168.1.0/24"],
            &["*"],
            gone + HOLD / 2,
        );
        assert_eq!(
            refused(&blocked),
            [("192.168.1.0/24".to_owned(), "overlap")],
            "still owned"
        );
        let after = gone + HOLD;
        assert_eq!(
            reg.route(ip("192.168.1.5"), after - Duration::from_secs(1)),
            Route::Offline {
                owner: "office".into()
            }
        );
        assert_eq!(
            reg.route(ip("192.168.1.5"), after),
            Route::Reserved,
            "released"
        );
        let taken = declare(&mut reg, "home", &["192.168.1.0/24"], &["*"], after);
        assert_eq!(accepted(&taken), ["192.168.1.0/24"]);
    }

    /// §8: the owner reconnecting inside the hold retakes its offers without a refusal.
    #[test]
    fn the_owner_retakes_its_offers_on_reconnect() {
        let mut reg = Registry::new(HOLD);
        let t0 = Instant::now();
        reg.connect("office", t0);
        declare(&mut reg, "office", &["192.168.1.0/24"], &["*"], t0);
        reg.disconnect("office", t0);
        let back = t0 + HOLD / 2;
        reg.connect("office", back);
        assert_eq!(
            reg.route(ip("192.168.1.5"), back),
            Route::Owned {
                owner: "office".into(),
                offer: offer("192.168.1.0/24")
            }
        );
        let again = declare(&mut reg, "office", &["192.168.1.0/24"], &["*"], back);
        assert_eq!(accepted(&again), ["192.168.1.0/24"]);
        assert!(again.refused.is_empty());
        // The old timer no longer applies.
        let later = t0 + HOLD * 2;
        assert!(matches!(
            reg.route(ip("192.168.1.5"), later),
            Route::Owned { .. }
        ));
    }

    /// A hold of zero releases at once; `Code` has the §2 spellings.
    #[test]
    fn a_zero_hold_releases_at_once_and_codes_are_spelt_as_on_the_wire() {
        let mut reg = Registry::new(Duration::ZERO);
        let t0 = Instant::now();
        reg.connect("office", t0);
        declare(&mut reg, "office", &["192.168.1.0/24"], &["*"], t0);
        reg.disconnect("office", t0);
        assert_eq!(reg.route(ip("192.168.1.5"), t0), Route::Unoffered);
        let codes: Vec<_> = [Code::NotAuthorised, Code::Overlap, Code::Invalid]
            .iter()
            .map(|c| c.as_str())
            .collect();
        assert_eq!(codes, ["not-authorised", "overlap", "invalid"]);
    }

    // ---- names in offers (0013 §15, crs-8q30) ----

    /// 0013 §15.1: `NET[:PORTS][/PROTO]@RESOLVER[,..]+DOMAIN[,..]`, as `--vpn-offer` writes
    /// it; each of `@` and `+` is optional, and Display writes it back.
    #[test]
    fn an_offer_reads_and_writes_its_resolvers_and_domains() {
        let o = offer("10.8.0.0/16:53,443/tcp@10.8.0.2,10.8.0.3+Home.Lan,corp.example");
        assert_eq!(
            (o.resolvers(), o.domains()),
            (
                &[ip("10.8.0.2"), ip("10.8.0.3")][..],
                &["home.lan".to_owned(), "corp.example".to_owned()][..]
            )
        );
        assert_eq!(
            o.to_string(),
            "10.8.0.0/16:53,443/tcp@10.8.0.2,10.8.0.3+home.lan,corp.example"
        );
        let bare = offer("10.8.0.0/16+home.lan");
        assert!(bare.resolvers().is_empty());
        assert_eq!(bare.to_string(), "10.8.0.0/16+home.lan");
        assert_eq!(offer("10.8.0.0/16").to_string(), "10.8.0.0/16");
    }

    #[test]
    fn a_bad_resolver_or_domain_is_an_invalid_offer() {
        for bad in [
            "10.8.0.0/16@nas+home.lan",
            "10.8.0.0/16@+home.lan",
            "10.8.0.0/16@10.8.0.2+",
            "10.8.0.0/16+lan",
            "10.8.0.0/16+home.lan,",
            "10.8.0.0/16+*.home.lan",
        ] {
            let e = bad.parse::<Offer>().unwrap_err();
            assert!(
                e.starts_with(&format!("invalid offer {bad:?}: ")),
                "{bad}: {e}"
            );
        }
    }

    /// An `offer` rule in its object form, with the suffixes and resolvers it may claim.
    fn named_rule(to: &str, domains: &[&str], resolvers: &[&str]) -> Rule {
        serde_json::from_value(serde_json::json!({
            "to": to, "domains": domains, "resolvers": resolvers,
        }))
        .unwrap_or_else(|e| panic!("{to}: {e}"))
    }

    fn named_offer(net: &str, resolvers: &[&str], domains: &[&str]) -> Offer {
        offer(net).with_names(
            resolvers.iter().map(|r| ip(r)).collect(),
            domains.iter().map(|d| (*d).to_owned()).collect(),
        )
    }

    fn declare_named(
        reg: &mut Registry,
        who: &str,
        offers: Vec<Offer>,
        rules: &[Rule],
        now: Instant,
    ) -> Declared {
        reg.declare(who, offers, rules, &limits(), now)
    }

    fn codes(d: &Declared) -> Vec<&'static str> {
        d.refused.iter().map(|(_, r)| r.code.as_str()).collect()
    }

    /// 0013 §15.1: a rule reads `domains` and `resolvers`; a suffix has two labels or more
    /// (`*.` allowed), and a bad one fails the load.
    #[test]
    fn an_offer_rule_reads_domains_and_resolvers_and_rejects_bad_suffixes() {
        let rule = named_rule(
            "192.168.1.0/24",
            &["Home.LAN", "*.corp.example"],
            &["192.168.1.1"],
        );
        assert_eq!(rule.domains, ["home.lan", "*.corp.example"]);
        assert_eq!(rule.resolvers, [ip("192.168.1.1")]);
        for bad in [
            "lan",
            "*.lan",
            ".home.lan",
            "home..lan",
            "",
            "a b.lan",
            "-x.lan",
        ] {
            let got = serde_json::from_value::<Rule>(serde_json::json!({
                "to": "192.168.1.0/24", "domains": [bad],
            }));
            assert!(got.is_err(), "{bad:?} should not load");
        }
        let got = serde_json::from_value::<Rule>(serde_json::json!({
            "to": "192.168.1.0/24", "resolvers": ["nas"],
        }));
        assert!(got.is_err());
    }

    /// 0013 §15.1: names ride the wire as `Resolvers` and `Domains`; an offer without them is
    /// the version 1 shape, byte for byte.
    #[test]
    fn names_round_trip_the_wire_and_a_plain_offer_is_unchanged() {
        let named = named_offer("192.168.1.0/24", &["192.168.1.1"], &["home.lan"]);
        let json = serde_json::to_string(&named.to_wire()).unwrap();
        assert_eq!(
            json,
            r#"{"Net":"192.168.1.0/24","Resolvers":["192.168.1.1"],"Domains":["home.lan"]}"#
        );
        assert_eq!(
            Offer::from_wire(&serde_json::from_str(&json).unwrap()),
            Ok(named)
        );
        let plain = serde_json::to_string(&offer("10.9.0.0/16").to_wire()).unwrap();
        assert_eq!(plain, r#"{"Net":"10.9.0.0/16"}"#);
    }

    /// 0013 §15.1: a suffix is accepted only inside a `domains` entry of the rule that
    /// authorises the prefix; `*.x` covers `x` and everything under it, `x` only itself.
    #[test]
    fn a_suffix_must_lie_inside_the_rules_domains() {
        let now = Instant::now();
        let rules = [named_rule(
            "192.168.1.0/24",
            &["home.lan", "*.lab.example"],
            &[],
        )];
        let mut reg = Registry::new(HOLD);
        let got = declare_named(
            &mut reg,
            "home",
            vec![named_offer(
                "192.168.1.0/24",
                &[],
                &["home.lan", "a.lab.example", "lab.example"],
            )],
            &rules,
            now,
        );
        assert_eq!(codes(&got), Vec::<&str>::new(), "{got:?}");
        assert_eq!(
            got.accepted[0].domains(),
            ["home.lan", "a.lab.example", "lab.example"]
        );

        let mut reg = Registry::new(HOLD);
        let got = declare_named(
            &mut reg,
            "home",
            vec![named_offer("192.168.1.0/24", &[], &["sub.home.lan"])],
            &rules,
            now,
        );
        assert_eq!(codes(&got), ["domain-not-authorised"]);
        // The refusal of the names does not refuse the prefix: it is accepted IP-only.
        assert_eq!(accepted(&got), ["192.168.1.0/24"]);
        assert!(got.accepted[0].domains().is_empty());
    }

    /// 0013 §15.1: no `domains` in the rule, no names: the offer stays IP-only.
    #[test]
    fn a_rule_without_domains_authorises_no_names() {
        let mut reg = Registry::new(HOLD);
        let got = declare_named(
            &mut reg,
            "home",
            vec![named_offer("192.168.1.0/24", &[], &["home.lan"])],
            &[named_rule("192.168.1.0/24", &[], &[])],
            Instant::now(),
        );
        assert_eq!(codes(&got), ["domain-not-authorised"]);
        assert_eq!(accepted(&got), ["192.168.1.0/24"]);
    }

    /// 0013 §15.1: a resolver lies inside its own offer, and inside the rule's `resolvers`
    /// when the rule names some.
    #[test]
    fn a_resolver_must_be_inside_the_offer_and_the_rules_list() {
        let now = Instant::now();
        let free = [named_rule("192.168.1.0/24", &["home.lan"], &[])];
        let mut reg = Registry::new(HOLD);
        let outside = named_offer("192.168.1.0/24", &["8.8.8.8"], &["home.lan"]);
        let got = declare_named(&mut reg, "home", vec![outside], &free, now);
        assert_eq!(codes(&got), ["resolver-outside-offer"]);
        assert_eq!(accepted(&got), ["192.168.1.0/24"]);
        assert!(got.accepted[0].domains().is_empty() && got.accepted[0].resolvers().is_empty());

        let bound = [named_rule(
            "192.168.1.0/24",
            &["home.lan"],
            &["192.168.1.53"],
        )];
        let mut reg = Registry::new(HOLD);
        let other = named_offer("192.168.1.0/24", &["192.168.1.99"], &["home.lan"]);
        assert_eq!(
            codes(&declare_named(&mut reg, "home", vec![other], &bound, now)),
            ["resolver-outside-offer"]
        );
        let mut reg = Registry::new(HOLD);
        let ok = named_offer("192.168.1.0/24", &["192.168.1.53"], &["home.lan"]);
        let got = declare_named(&mut reg, "home", vec![ok], &bound, now);
        assert!(got.refused.is_empty(), "{got:?}");
        assert_eq!(got.accepted[0].resolvers(), [ip("192.168.1.53")]);
    }

    /// 0013 §15.1: two identities never hold the same suffix or one nested in the other, and
    /// the refusal does not name the other; one identity's own redeclare is not a clash.
    #[test]
    fn suffixes_never_overlap_across_identities() {
        let now = Instant::now();
        let wild = |net| [named_rule(net, &["*.corp.example"], &[])];
        let mut reg = Registry::new(HOLD);
        let a = declare_named(
            &mut reg,
            "office",
            vec![named_offer("192.168.1.0/24", &[], &["a.corp.example"])],
            &wild("192.168.1.0/24"),
            now,
        );
        assert!(a.refused.is_empty(), "{a:?}");
        for claimed in ["a.corp.example", "x.a.corp.example", "corp.example"] {
            let got = declare_named(
                &mut reg,
                "home",
                vec![named_offer("10.9.0.0/16", &[], &[claimed])],
                &wild("10.9.0.0/16"),
                now,
            );
            assert_eq!(codes(&got), ["domain-overlap"], "{claimed}");
            assert_eq!(
                accepted(&got),
                ["10.9.0.0/16"],
                "the prefix is still accepted"
            );
            assert_eq!(got.refused[0].1.owner.as_deref(), Some("office"));
            assert!(!got.refused[0].1.reason.contains("office"));
        }
        let again = declare_named(
            &mut reg,
            "office",
            vec![named_offer("192.168.1.0/24", &[], &["a.corp.example"])],
            &wild("192.168.1.0/24"),
            now,
        );
        assert!(again.refused.is_empty(), "{again:?}");
        let sibling = declare_named(
            &mut reg,
            "home",
            vec![named_offer("10.9.0.0/16", &[], &["b.corp.example"])],
            &wild("10.9.0.0/16"),
            now,
        );
        assert!(sibling.refused.is_empty(), "{sibling:?}");
    }

    /// 0013 §15.2: a name goes to the owner of the longest matching suffix, case aside and
    /// with or without a trailing dot; an unmatched name is unoffered, never egress.
    #[test]
    fn a_name_routes_to_the_longest_matching_suffix() {
        let now = Instant::now();
        let mut reg = Registry::new(HOLD);
        let rules_a = [named_rule("192.168.1.0/24", &["home.lan"], &[])];
        declare_named(
            &mut reg,
            "home",
            vec![named_offer("192.168.1.0/24", &[], &["home.lan"])],
            &rules_a,
            now,
        );
        let owner = |name: &str| match reg.route_name(name, now) {
            Route::Owned { owner, .. } => Some(owner),
            _ => None,
        };
        assert_eq!(owner("nas.home.lan").as_deref(), Some("home"));
        assert_eq!(owner("NAS.Home.LAN.").as_deref(), Some("home"));
        assert_eq!(owner("home.lan").as_deref(), Some("home"));
        assert_eq!(owner("nas.example.org"), None);
        assert_eq!(owner("xhome.lan"), None, "a suffix matches whole labels");
        assert_eq!(reg.route_name("nas.example.org", now), Route::Unoffered);
    }

    /// 0013 §15.3, §8: a name whose owner is offline within the hold fails at once; after the
    /// hold the suffix is free for another identity.
    #[test]
    fn a_name_of_an_offline_owner_fails_until_the_hold_ends() {
        let t0 = Instant::now();
        let mut reg = Registry::new(HOLD);
        reg.connect("home", t0);
        let rules = [named_rule("192.168.1.0/24", &["home.lan"], &[])];
        declare_named(
            &mut reg,
            "home",
            vec![named_offer("192.168.1.0/24", &[], &["home.lan"])],
            &rules,
            t0,
        );
        reg.disconnect("home", t0);
        assert_eq!(
            reg.route_name("nas.home.lan", t0 + Duration::from_secs(5)),
            Route::Offline {
                owner: "home".into()
            }
        );
        assert_eq!(
            reg.route_name("nas.home.lan", t0 + HOLD + Duration::from_secs(1)),
            Route::Unoffered
        );
    }

    /// 0013 §15.1: suffixes are compared lower case, so a claim in capitals is the same suffix.
    #[test]
    fn a_claimed_suffix_is_compared_in_lower_case() {
        let mut reg = Registry::new(HOLD);
        let got = declare_named(
            &mut reg,
            "home",
            vec![named_offer("192.168.1.0/24", &[], &["Home.LAN"])],
            &[named_rule("192.168.1.0/24", &["home.lan"], &[])],
            Instant::now(),
        );
        assert!(got.refused.is_empty(), "{got:?}");
        assert_eq!(got.accepted[0].domains(), ["home.lan"]);
    }

    /// 0013 §15.2: a name is served by the accepted offer with the longest matching suffix;
    /// outside every accepted offer's domains it is refused, never resolved.
    #[test]
    fn a_name_needs_an_accepted_offer_that_answers_for_it() {
        let offers = vec![
            named_offer("192.168.1.0/24", &["192.168.1.1"], &["home.lan"]),
            named_offer("10.9.0.0/16", &[], &["lab.example"]),
            offer("172.16.0.0/12"),
        ];
        let net = |n: &str| check_name(&offers, n).map(|o| o.net.to_string());
        assert_eq!(net("nas.home.lan"), Ok("192.168.1.0/24".into()));
        assert_eq!(net("A.B.LAB.example."), Ok("10.9.0.0/16".into()));
        assert_eq!(net("home.lan"), Ok("192.168.1.0/24".into()));
        assert_eq!(net("example.org"), Err(FlowRefusal::NameNotOffered));
        assert_eq!(net("xhome.lan"), Err(FlowRefusal::NameNotOffered));
        assert_eq!(
            check_name(&[], "nas.home.lan"),
            Err(FlowRefusal::NameNotOffered)
        );
    }

    /// 0013 §15.2: of what the owner's resolver answered, only the addresses the flow could
    /// have been opened to by address survive, in the resolver's order.
    #[test]
    fn resolved_addresses_outside_the_offers_are_discarded() {
        let offers = offers(&["192.168.1.0/24:22,443/tcp", "10.9.0.0/16"]);
        let addrs = [
            ip("8.8.8.8"),
            ip("192.168.1.9"),
            ip("10.9.0.4"),
            ip("127.0.0.1"),
        ];
        let got = screen_resolved(&offers, &addrs, 22, Proto::Tcp);
        assert_eq!(got, [dst("192.168.1.9:22"), dst("10.9.0.4:22")]);
        // The port and protocol are the offer's too.
        let got = screen_resolved(&offers, &addrs, 80, Proto::Tcp);
        assert_eq!(got, [dst("10.9.0.4:80")]);
        assert!(screen_resolved(&offers, &[ip("8.8.8.8")], 22, Proto::Tcp).is_empty());
    }

    fn discovery_rule(to: &str, kinds: &[&str], services: &[&str]) -> Rule {
        serde_json::from_value(serde_json::json!({
            "to": to, "discovery": kinds, "services": services,
        }))
        .unwrap_or_else(|e| panic!("{to}: {e}"))
    }

    fn ask(rule: &Rule, offer: &str) -> Declared {
        let mut reg = Registry::new(HOLD);
        declare_named(
            &mut reg,
            "office",
            vec![self::offer(offer)],
            std::slice::from_ref(rule),
            Instant::now(),
        )
    }

    /// 0013 §16.2: `~KIND[,KIND][=TYPE;TYPE]` ends the offer's text form, after the names.
    #[test]
    fn an_offer_reads_and_writes_its_discovery() {
        let o =
            offer("192.168.1.0/24:80/tcp@192.168.1.1+home.lan~mdns,ssdp=_ipp._tcp;upnp:rootdevice");
        let d = o.discovery().expect("discovery");
        assert_eq!(d.to_string(), "mdns,ssdp=_ipp._tcp;upnp:rootdevice");
        assert_eq!(o.domains(), ["home.lan".to_owned()]);
        assert_eq!(
            o.to_string(),
            "192.168.1.0/24:80/tcp@192.168.1.1+home.lan~mdns,ssdp=_ipp._tcp;upnp:rootdevice"
        );
        assert_eq!(offer("10.0.0.0/8~mdns").to_string(), "10.0.0.0/8~mdns");
        assert!(offer("10.0.0.0/8").discovery().is_none());
    }

    #[test]
    fn a_bad_discovery_makes_an_invalid_offer() {
        for bad in [
            "10.0.0.0/8~",
            "10.0.0.0/8~dns",
            "10.0.0.0/8~mdns=",
            "10.0.0.0/8~mdns~ssdp",
        ] {
            assert!(bad.parse::<Offer>().is_err(), "{bad}");
        }
    }

    #[test]
    fn discovery_round_trips_the_wire_and_a_plain_offer_is_unchanged() {
        let o = offer("192.168.1.0/24~mdns=_ipp._tcp");
        let json = serde_json::to_string(&o.to_wire()).unwrap();
        assert_eq!(
            json,
            r#"{"Net":"192.168.1.0/24","Discovery":{"Kinds":["mdns"],"Services":["_ipp._tcp"]}}"#
        );
        assert_eq!(
            Offer::from_wire(&serde_json::from_str(&json).unwrap()),
            Ok(o)
        );
    }

    /// 0013 §16.2: off unless the identity's rule allows it; a refusal keeps the prefix.
    #[test]
    fn discovery_is_refused_without_a_rule_that_allows_it_and_the_prefix_stays() {
        let got = ask(&rules(&["192.168.1.0/24"])[0], "192.168.1.0/24~mdns");
        assert_eq!(codes(&got), ["discovery-not-authorised"]);
        assert_eq!(accepted(&got), ["192.168.1.0/24"]);
        assert!(got.accepted[0].discovery().is_none());
    }

    #[test]
    fn discovery_inside_the_rule_is_accepted_as_asked() {
        let rule = discovery_rule("192.168.1.0/24", &["mdns"], &[]);
        for ok in ["192.168.1.0/24~mdns", "192.168.1.0/24~mdns=_ipp._tcp"] {
            let got = ask(&rule, ok);
            assert!(got.refused.is_empty(), "{ok}: {got:?}");
            assert_eq!(accepted(&got), [ok]);
        }
    }

    #[test]
    fn discovery_beyond_the_rule_is_refused_whole_never_narrowed() {
        let rule = discovery_rule("192.168.1.0/24", &["mdns"], &[]);
        for beyond in [
            "192.168.1.0/24~mdns,ssdp",
            "192.168.1.0/24~ssdp",
            "192.168.1.0/24~mdns=_smb._tcp",
            "192.168.1.0/24~mdns=*",
        ] {
            let got = ask(&rule, beyond);
            assert_eq!(codes(&got), ["discovery-not-authorised"], "{beyond}");
            assert!(got.accepted[0].discovery().is_none(), "{beyond}");
        }
    }

    #[test]
    fn a_rule_that_lists_services_is_the_ceiling_and_can_allow_what_the_built_in_list_does_not() {
        let rule = discovery_rule("192.168.1.0/24", &["mdns"], &["_smb._tcp"]);
        assert!(
            ask(&rule, "192.168.1.0/24~mdns=_smb._tcp")
                .refused
                .is_empty()
        );
        assert_eq!(
            codes(&ask(&rule, "192.168.1.0/24~mdns=_ipp._tcp")),
            ["discovery-not-authorised"]
        );
        let star = discovery_rule("192.168.1.0/24", &["mdns"], &["*"]);
        assert!(ask(&star, "192.168.1.0/24~mdns=*").refused.is_empty());
    }

    #[test]
    fn a_rule_reads_discovery_kinds_and_rejects_the_rest() {
        let rule = discovery_rule("192.168.1.0/24", &["mdns", "ssdp"], &["_ipp._tcp"]);
        assert_eq!(rule.discovery.unwrap().to_string(), "mdns,ssdp=_ipp._tcp");
        for bad in [
            serde_json::json!({"to": "10.0.0.0/8", "discovery": ["dns"]}),
            serde_json::json!({"to": "10.0.0.0/8", "services": ["_ipp._tcp"]}),
            serde_json::json!({"to": "10.0.0.0/8", "discovery": []}),
        ] {
            assert!(
                serde_json::from_value::<Rule>(bad.clone()).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn the_offers_an_identity_holds_are_listed_with_their_discovery() {
        let now = Instant::now();
        let mut reg = Registry::new(HOLD);
        let rule = discovery_rule("192.168.1.0/24", &["mdns"], &[]);
        let got = declare_named(
            &mut reg,
            "lab",
            vec![offer("192.168.1.0/24~mdns")],
            &[rule],
            now,
        );
        assert!(got.refused.is_empty(), "{got:?}");
        let held = reg.offers_of("lab");
        assert_eq!(held.len(), 1);
        assert!(held[0].discovery().is_some());
        assert!(reg.offers_of("nobody").is_empty());
    }
}
