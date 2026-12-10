//! The evaluator of the extension API (decision 0016 §7): allow and deny rules in the grammar
//! of 0013 §10, and one function that decides a flow. Experimental: use it as
//! `chisel_rs::ext::policy`.
//!
//! These are types of this API's own around [`crate::policy`], so that the built-ins can
//! change theirs without breaking an extension.

use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;

use serde::Deserialize;

use crate::mappings::Proto as CoreProto;
use crate::policy as core;

/// One rule, `[FROM ->] TO[:PORTS][/PROTO]` or its JSON object form.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct Rule(core::Rule);

impl FromStr for Rule {
    type Err = String;

    fn from_str(s: &str) -> Result<Rule, String> {
        s.parse().map(Rule)
    }
}

impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// An `allow` and a `deny` list, as `{"allow": [..], "deny": [..]}`. Without an `allow` list a
/// grant allows nothing, and a global list leaves the grants to decide.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct Lists(core::Lists);

impl Lists {
    pub fn new(allow: Option<Vec<Rule>>, deny: Vec<Rule>) -> Lists {
        let rules = |rules: Vec<Rule>| rules.into_iter().map(|r| r.0).collect();
        Lists(core::Lists {
            allow: allow.map(rules),
            deny: rules(deny),
        })
    }
}

/// Read [`Lists`] from JSON; `Err` is the parser's message.
pub fn parse_lists(text: &str) -> Result<Lists, String> {
    core::parse_lists(text).map(Lists)
}

/// The transport of a flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Proto {
    Tcp,
    Udp,
}

/// Who opens a flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Consumer<'a> {
    /// A server-side proxy: `@local`.
    Local,
    /// A client, by identity name and pool address.
    Identity {
        name: &'a str,
        address: Option<IpAddr>,
    },
}

/// A flow to decide: who, to where, over what.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Flow<'a> {
    pub consumer: Consumer<'a>,
    pub dst: SocketAddr,
    pub proto: Proto,
    /// The host name that was asked for, which `dst` is one answer of.
    pub host: Option<&'a str>,
}

impl<'a> Flow<'a> {
    pub fn new(consumer: Consumer<'a>, dst: SocketAddr, proto: Proto) -> Flow<'a> {
        Flow {
            consumer,
            dst,
            proto,
            host: None,
        }
    }

    /// The same flow, asked for by the name `host`.
    #[must_use]
    pub fn with_host(mut self, host: &'a str) -> Flow<'a> {
        self.host = Some(host);
        self
    }

    fn to_core(self) -> core::Flow<'a> {
        core::Flow {
            consumer: match self.consumer {
                Consumer::Local => core::Consumer::Local,
                Consumer::Identity { name, address } => core::Consumer::Identity { name, address },
            },
            dst: self.dst,
            proto: match self.proto {
                Proto::Tcp => CoreProto::Tcp,
                Proto::Udp => CoreProto::Udp,
            },
            host: self.host,
        }
    }
}

/// Why a flow was refused; `Display` is the reason an audit line gives (0013 §10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Denial {
    /// Loopback, link-local or unspecified, and no grant rule names it.
    InternalAddress,
    /// A deny rule matched: the global list's, or the grant's, by position.
    Deny { global: bool, index: usize },
    /// No grant rule covers the consumer and address.
    NoAllowRule,
    /// A grant rule covers them, but not this port or protocol.
    PortProto,
    /// The grant permits it, the global allow list does not.
    GlobalAllow,
}

impl From<core::Denial> for Denial {
    fn from(d: core::Denial) -> Denial {
        match d {
            core::Denial::InternalAddress => Denial::InternalAddress,
            core::Denial::Deny { global, index } => Denial::Deny { global, index },
            core::Denial::NoAllowRule => Denial::NoAllowRule,
            core::Denial::PortProto => Denial::PortProto,
            core::Denial::GlobalAllow => Denial::GlobalAllow,
        }
    }
}

impl From<Denial> for core::Denial {
    fn from(d: Denial) -> core::Denial {
        match d {
            Denial::InternalAddress => core::Denial::InternalAddress,
            Denial::Deny { global, index } => core::Denial::Deny { global, index },
            Denial::NoAllowRule => core::Denial::NoAllowRule,
            Denial::PortProto => core::Denial::PortProto,
            Denial::GlobalAllow => core::Denial::GlobalAllow,
        }
    }
}

impl fmt::Display for Denial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        core::Denial::from(*self).fmt(f)
    }
}

impl std::error::Error for Denial {}

/// Decide `flow` for a `grant` against the `global` lists, in the order of 0013 §10: the
/// internal-address rule, global deny, grant deny, grant allow and global allow, ports and
/// protocol.
pub fn evaluate(grant: &Lists, global: &Lists, flow: &Flow<'_>) -> Result<(), Denial> {
    evaluate_against(grant, &global.0, flow)
}

/// [`evaluate`] against the core's own lists, as the live snapshot holds them.
pub(super) fn evaluate_against(
    grant: &Lists,
    global: &core::Lists,
    flow: &Flow<'_>,
) -> Result<(), Denial> {
    let allow = grant.0.allow.as_deref().unwrap_or_default();
    core::evaluate(allow, &grant.0.deny, global, &flow.to_core()).map_err(Denial::from)
}
