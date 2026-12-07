//! The `mappings` permission of a key identity (decision 0011 §3): how many dynamic mappings
//! it may hold, how fast it may change them, and the allowlist they are checked against.
//! Deny by default: a request matches a rule or is refused.

use std::fmt;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use serde::Deserialize;

use crate::extensions::validate_domain;
use crate::policy::{self, Consumer, Flow, Lists, Rule};
use crate::prefix::{Prefix, internal};

pub mod wire;

/// One identity's `mappings` object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappingPolicy {
    /// Concurrent dynamic mappings across the identity's sessions, 1 to 256.
    pub max: u16,
    /// Its own add/remove rate, instead of the server's default.
    pub rate: Option<Rate>,
    /// What the server may dial for its forward mappings.
    pub forward: Vec<ForwardRule>,
    /// What the server may bind for its reverse mappings.
    pub reverse: Vec<ReverseRule>,
    /// What it may not dial or bind, in the shared rule forms (0013 §10), by address: wins
    /// over `forward` and `reverse` and over the global allow list.
    pub deny: Vec<Rule>,
}

/// `<count>/s` or `<count>/m`: a token bucket of `count` per `per`, with a burst of twice the
/// count (0011 §7's default, 10/s burst 20).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rate {
    pub count: u32,
    pub per: Duration,
}

impl Rate {
    pub fn burst(&self) -> u32 {
        self.count.saturating_mul(2)
    }
}

/// As written in the identities file: `10/s`, `30/m`.
impl fmt::Display for Rate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let unit = if self.per == Duration::from_secs(60) {
            "m"
        } else {
            "s"
        };
        write!(f, "{}/{unit}", self.count)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proto {
    Tcp,
    Udp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardRule {
    pub to: Target,
    pub ports: Ports,
    /// `None` allows both.
    pub proto: Option<Proto>,
    /// Live connections per mapping; `None` is unlimited.
    pub conns: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReverseRule {
    pub bind: IpAddr,
    pub ports: Ports,
    pub proto: Option<Proto>,
    pub conns: Option<u32>,
}

/// A forward rule's `to`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// An address block; a bare address is a block of one.
    Cidr(Prefix),
    /// An exact host name, lowercase.
    Name(String),
    /// `*.<suffix>`: one label, then the suffix (lowercase, without the `*.`).
    Wildcard(String),
}

/// `ports`: ports and inclusive ranges, 1 to 65535.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ports(Vec<(u16, u16)>);

impl Ports {
    /// Reads `22,8000-8099`; `None` when a port is not 1 to 65535 or a range is backwards.
    pub(crate) fn parse(s: &str) -> Option<Ports> {
        let port = |p: &str| {
            Some(p)
                .filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))?
                .parse::<u16>()
                .ok()
                .filter(|p| *p != 0)
        };
        s.split(',')
            .map(|part| match part.split_once('-') {
                Some((a, b)) => Some((port(a)?, port(b)?)).filter(|(a, b)| a <= b),
                None => port(part).map(|p| (p, p)),
            })
            .collect::<Option<Vec<_>>>()
            .map(Ports)
    }

    /// The listed ranges, ports as one-port ranges.
    pub(crate) fn ranges(&self) -> &[(u16, u16)] {
        &self.0
    }

    /// `port` is listed. A privileged port (below 1024) counts only when its range lies
    /// wholly below 1024, a single port included, unless `allow_privileged` (0011 §3).
    pub fn allows(&self, port: u16, allow_privileged: bool) -> bool {
        self.0.iter().any(|&(a, b)| {
            (a..=b).contains(&port) && (port >= 1024 || b < 1024 || allow_privileged)
        })
    }
}

/// As written in a rule: `22,8000-8099`.
impl fmt::Display for Ports {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, &(a, b)) in self.0.iter().enumerate() {
            let sep = if i == 0 { "" } else { "," };
            if a == b {
                write!(f, "{sep}{a}")?;
            } else {
                write!(f, "{sep}{a}-{b}")?;
            }
        }
        Ok(())
    }
}

/// As written in a rule: `tcp`, `udp`.
impl fmt::Display for Proto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Proto::Tcp => "tcp",
            Proto::Udp => "udp",
        })
    }
}

fn proto_ok(rule: Option<Proto>, proto: Proto) -> bool {
    rule.is_none_or(|r| r == proto)
}

/// Why a requested mapping was refused; `Display` is the reply text and the audit reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Denial(String);

impl fmt::Display for Denial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Denial {}

/// `host:port`, with `[]` around an IPv6 address, then `/udp` for UDP.
fn endpoint(host: &str, port: u16, proto: Proto) -> String {
    let addr = match host.parse::<IpAddr>() {
        Ok(ip) => SocketAddr::new(ip, port).to_string(),
        Err(_) => format!("{host}:{port}"),
    };
    match proto {
        Proto::Tcp => addr,
        Proto::Udp => format!("{addr}/udp"),
    }
}

impl MappingPolicy {
    /// May the server bind `bind:port` for a reverse mapping? `bind` must be an address a
    /// rule lists exactly.
    pub fn check_reverse(
        &self,
        bind: &str,
        port: u16,
        proto: Proto,
        allow_privileged: bool,
    ) -> Result<(), Denial> {
        let ip = bind.parse::<IpAddr>().ok();
        let allowed = self.reverse.iter().any(|r| {
            Some(r.bind) == ip && r.ports.allows(port, allow_privileged) && proto_ok(r.proto, proto)
        });
        if allowed {
            Ok(())
        } else {
            Err(Denial(format!(
                "reverse bind {} not allowed",
                endpoint(bind, port, proto)
            )))
        }
    }

    /// May the server dial `host:port` for a forward mapping? A name is resolved once with
    /// `resolve` and each address checked; `Ok` holds the allowed ones, in the resolver's
    /// order, which are all the server dials, so neither a disallowed address nor a changed
    /// DNS answer is ever reached. A name with no allowed address is denied.
    pub fn check_forward(
        &self,
        host: &str,
        port: u16,
        proto: Proto,
        allow_privileged: bool,
        resolve: impl FnOnce(&str) -> io::Result<Vec<IpAddr>>,
    ) -> Result<Vec<IpAddr>, Denial> {
        let rules: Vec<&ForwardRule> = self
            .forward
            .iter()
            .filter(|r| r.ports.allows(port, allow_privileged) && proto_ok(r.proto, proto))
            .collect();
        let shown = endpoint(host, port, proto);
        let (addrs, name) = match host.parse::<IpAddr>() {
            Ok(ip) => (vec![ip], None),
            Err(_) => {
                let name = host.to_ascii_lowercase();
                if !rules.iter().any(|r| r.to.might_reach(&name)) {
                    return Err(Denial(format!("forward {shown} not allowed")));
                }
                let addrs = match resolve(host) {
                    Ok(a) if a.is_empty() => Err("no addresses".to_owned()),
                    Ok(a) => Ok(a),
                    Err(e) => Err(e.to_string()),
                }
                .map_err(|e| Denial(format!("forward {shown} not allowed: cannot resolve: {e}")))?;
                (addrs, Some(name))
            }
        };
        let allowed = |ip: IpAddr| {
            rules.iter().any(|r| match &r.to {
                Target::Cidr(c) => c.reaches(ip),
                to => name.as_deref().is_some_and(|n| to.names(n)) && !internal(ip),
            })
        };
        let kept: Vec<IpAddr> = addrs.iter().copied().filter(|ip| allowed(*ip)).collect();
        match (kept.is_empty(), name) {
            (false, _) => Ok(kept),
            (true, Some(_)) => Err(Denial(format!(
                "forward {shown} ({}) not allowed",
                addrs[0]
            ))),
            (true, None) => Err(Denial(format!("forward {shown} not allowed"))),
        }
    }
}

impl MappingPolicy {
    /// What the deny lists and the global allow list leave of `addrs`, the checked
    /// addresses of a forward mapping to `host:port` for `consumer` (0013 §10): a deny, by
    /// address or by the `host` name asked for, wins over the rule that allowed the address. Denied addresses are dropped, and all of them
    /// denied is the first one's denial.
    pub fn screen_forward(
        &self,
        consumer: &Consumer<'_>,
        global: &Lists,
        host: &str,
        addrs: &[IpAddr],
        port: u16,
        proto: Proto,
    ) -> Result<Vec<IpAddr>, Denial> {
        let mut kept = Vec::new();
        let mut first = None;
        for &ip in addrs {
            match self.screen(
                consumer,
                global,
                Some(host),
                SocketAddr::new(ip, port),
                proto,
            ) {
                Ok(()) => kept.push(ip),
                Err(why) => {
                    first.get_or_insert((ip, why));
                }
            }
        }
        match first {
            Some((ip, why)) if kept.is_empty() => Err(Denial(format!(
                "forward {} not allowed: {why}",
                endpoint(&ip.to_string(), port, proto)
            ))),
            _ => Ok(kept),
        }
    }

    /// [`screen_forward`](Self::screen_forward) for the reverse bind `bind:port`.
    pub fn screen_reverse(
        &self,
        consumer: &Consumer<'_>,
        global: &Lists,
        bind: &str,
        port: u16,
        proto: Proto,
    ) -> Result<(), Denial> {
        let Ok(ip) = bind.parse::<IpAddr>() else {
            return Ok(());
        };
        self.screen(consumer, global, None, SocketAddr::new(ip, port), proto)
            .map_err(|why| {
                Denial(format!(
                    "reverse bind {} not allowed: {why}",
                    endpoint(bind, port, proto)
                ))
            })
    }

    fn screen(
        &self,
        consumer: &Consumer<'_>,
        global: &Lists,
        host: Option<&str>,
        dst: SocketAddr,
        proto: Proto,
    ) -> Result<(), policy::Denial> {
        let flow = Flow {
            consumer: *consumer,
            dst,
            proto,
            host,
        };
        policy::screen(&self.deny, global, &flow)
    }

    /// The connection cap of a reverse mapping on `bind:port`: the smallest `conns` among
    /// the rules that allow it; `None` is unlimited (§7).
    pub fn reverse_conns(
        &self,
        bind: &str,
        port: u16,
        proto: Proto,
        allow_privileged: bool,
    ) -> Option<u32> {
        let ip = bind.parse::<IpAddr>().ok();
        self.reverse
            .iter()
            .filter(|r| {
                Some(r.bind) == ip
                    && r.ports.allows(port, allow_privileged)
                    && proto_ok(r.proto, proto)
            })
            .filter_map(|r| r.conns)
            .min()
    }

    /// The connection cap of a forward mapping to `host:port`, whose checked addresses are
    /// `addrs`: the smallest `conns` among the rules that allow any of them.
    pub fn forward_conns(
        &self,
        host: &str,
        addrs: &[IpAddr],
        port: u16,
        proto: Proto,
        allow_privileged: bool,
    ) -> Option<u32> {
        let name = host
            .parse::<IpAddr>()
            .is_err()
            .then(|| host.to_ascii_lowercase());
        self.forward
            .iter()
            .filter(|r| r.ports.allows(port, allow_privileged) && proto_ok(r.proto, proto))
            .filter(|r| match &r.to {
                Target::Cidr(c) => addrs.iter().any(|ip| c.contains(*ip)),
                to => name.as_deref().is_some_and(|n| to.names(n)),
            })
            .filter_map(|r| r.conns)
            .min()
    }
}

impl Target {
    pub(crate) fn parse(s: &str) -> Result<Target, String> {
        if s.contains('/') || s.parse::<IpAddr>().is_ok() {
            return Prefix::parse(s).map(Target::Cidr);
        }
        let hostname = |h: &str| {
            validate_domain(h).map_err(|_| "expected a CIDR, an address or a host name".to_owned())
        };
        match s.strip_prefix("*.") {
            Some(suffix) => {
                hostname(suffix).map(|()| Target::Wildcard(suffix.to_ascii_lowercase()))
            }
            None => hostname(s).map(|()| Target::Name(s.to_ascii_lowercase())),
        }
    }

    /// This name rule matches the lowercase host name `name`.
    pub(crate) fn names(&self, name: &str) -> bool {
        match self {
            Target::Cidr(_) => false,
            Target::Name(n) => n == name,
            Target::Wildcard(suffix) => name
                .strip_suffix(suffix.as_str())
                .and_then(|label| label.strip_suffix('.'))
                .is_some_and(|label| !label.is_empty() && !label.contains('.')),
        }
    }

    /// A name may reach this rule: a CIDR rule (after resolving) or a rule naming it.
    fn might_reach(&self, name: &str) -> bool {
        matches!(self, Target::Cidr(_)) || self.names(name)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPolicy {
    max: u64,
    rate: Option<String>,
    #[serde(default)]
    forward: Vec<RawForward>,
    #[serde(default)]
    reverse: Vec<RawReverse>,
    /// Rules of the shared grammar, parsed one by one so an error names the rule.
    #[serde(default)]
    deny: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawForward {
    to: String,
    ports: String,
    proto: Option<String>,
    conns: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawReverse {
    bind: String,
    ports: String,
    proto: Option<String>,
    conns: Option<u32>,
}

/// Parse an identity's `mappings` object. Strict: an unknown field, a bad value or an
/// out-of-range number is an error, so an older server never ignores a newer permission.
pub fn parse_policy(value: &serde_json::Value) -> Result<MappingPolicy, String> {
    let raw = RawPolicy::deserialize(value).map_err(|e| e.to_string())?;
    if !(1..=256).contains(&raw.max) {
        return Err(format!("max {} is out of range (1 to 256)", raw.max));
    }
    let forward = numbered("forward", &raw.forward, |r| {
        Ok(ForwardRule {
            to: Target::parse(&r.to).map_err(|e| format!("to {:?}: {e}", r.to))?,
            ports: ports(&r.ports)?,
            proto: proto(r.proto.as_deref())?,
            conns: conns(r.conns)?,
        })
    })?;
    let reverse = numbered("reverse", &raw.reverse, |r| {
        Ok(ReverseRule {
            bind: r.bind.parse().map_err(|_| {
                format!(
                    "bind {:?}: expected an IP address such as 127.0.0.1",
                    r.bind
                )
            })?,
            ports: ports(&r.ports)?,
            proto: proto(r.proto.as_deref())?,
            conns: conns(r.conns)?,
        })
    })?;
    let deny = numbered("deny", &raw.deny, |r| {
        serde_json::from_value::<Rule>(r.clone()).map_err(|e| e.to_string())
    })?;
    Ok(MappingPolicy {
        max: raw.max as u16,
        rate: raw.rate.as_deref().map(rate).transpose()?,
        forward,
        reverse,
        deny,
    })
}

/// Parse each of a policy's `kind` rules; an error names the rule by its place, from 1.
fn numbered<R, T>(
    kind: &str,
    raws: &[R],
    parse: impl Fn(&R) -> Result<T, String>,
) -> Result<Vec<T>, String> {
    raws.iter()
        .enumerate()
        .map(|(i, r)| parse(r).map_err(|e| format!("{kind} rule {}: {e}", i + 1)))
        .collect()
}

fn ports(s: &str) -> Result<Ports, String> {
    Ports::parse(s).ok_or_else(|| {
        format!("ports {s:?}: expected ports and ranges from 1 to 65535, such as 22,8000-8099")
    })
}

fn proto(s: Option<&str>) -> Result<Option<Proto>, String> {
    match s {
        None => Ok(None),
        Some("tcp") => Ok(Some(Proto::Tcp)),
        Some("udp") => Ok(Some(Proto::Udp)),
        Some(other) => Err(format!("proto {other:?}: expected tcp or udp")),
    }
}

fn conns(n: Option<u32>) -> Result<Option<u32>, String> {
    match n {
        Some(0) => Err("conns 0: expected at least 1".into()),
        n => Ok(n),
    }
}

fn rate(s: &str) -> Result<Rate, String> {
    let bad = || format!("rate {s:?} is not <count>/s or <count>/m");
    let (count, unit) = s.split_once('/').ok_or_else(bad)?;
    let count: u32 = count
        .parse()
        .ok()
        .filter(|c| *c > 0 && count.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(bad)?;
    let per = match unit {
        "s" => Duration::from_secs(1),
        "m" => Duration::from_secs(60),
        _ => return Err(bad()),
    };
    Ok(Rate { count, per })
}
