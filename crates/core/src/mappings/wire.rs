//! The `mappings` capability on the wire (decision 0011 §2, §4): `mapping-add@D`,
//! `mapping-remove@D` and `mapping-list@D` global requests with JSON payloads, and the
//! `mapping-conn@D` channel, `D` being the session's extension domain.

use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::{MappingPolicy, Rate};
use crate::extensions::Capability;

/// `mappings`, version 1. Its requests and channel are named `<op>@<domain>`.
pub const CAPABILITY: Capability = Capability {
    name: "mappings",
    versions: &[1],
    wire_names: true,
};

pub const ADD: &str = "mapping-add";
pub const REMOVE: &str = "mapping-remove";
pub const LIST: &str = "mapping-list";
/// The channel type of one mapped connection.
pub const CONN: &str = "mapping-conn";

/// `<op>@<domain>`.
pub fn wire_name(op: &str, domain: &str) -> String {
    format!("{op}@{domain}")
}

/// The largest request payload a server reads (§7).
pub const MAX_PAYLOAD: usize = 4096;

/// The add/remove rate of an identity without its own `rate` (§7): 10/s, burst 20.
pub const DEFAULT_RATE: Rate = Rate {
    count: 10,
    per: Duration::from_secs(1),
};

/// The answer's `Data.mappings`: the identity's limits, so a client can show them (§2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    #[serde(rename = "Max")]
    pub max: u16,
    #[serde(rename = "Rate")]
    pub rate: String,
}

impl Limits {
    pub fn of(policy: &MappingPolicy) -> Limits {
        Limits {
            max: policy.max,
            rate: policy.rate.unwrap_or(DEFAULT_RATE).to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddRequest {
    #[serde(rename = "Id")]
    pub id: String,
    /// One remote in chisel's syntax.
    #[serde(rename = "Remote")]
    pub remote: String,
    /// Change the mapping `id` atomically instead of adding one.
    #[serde(rename = "Replace", default)]
    pub replace: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddReply {
    #[serde(rename = "Id")]
    pub id: String,
    /// The server's listener, for a reverse mapping.
    #[serde(rename = "Bound", default, skip_serializing_if = "Option::is_none")]
    pub bound: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoveRequest {
    #[serde(rename = "Id")]
    pub id: String,
    /// How long live connections may drain, as a duration (`0s`).
    #[serde(rename = "Drain", default)]
    pub drain: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveReply {
    #[serde(rename = "Id")]
    pub id: String,
    /// Live connections closed by the reply.
    #[serde(rename = "Closed")]
    pub closed: usize,
    /// Live connections left to drain, closed at the `Drain` deadline if still open; the
    /// listener is already closed and the id already free (0011 §5). Absent when none.
    #[serde(rename = "Draining", default, skip_serializing_if = "is_zero")]
    pub draining: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// The longest `Drain` of a `mapping-remove@D` (0011 §4).
pub const MAX_DRAIN: std::time::Duration = std::time::Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListRequest {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListReply {
    #[serde(rename = "Mappings")]
    pub mappings: Vec<Listed>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    #[serde(rename = "Id")]
    pub id: String,
    #[serde(rename = "Remote")]
    pub remote: String,
    #[serde(rename = "Conns")]
    pub conns: usize,
    /// When it was added, RFC 3339.
    #[serde(rename = "Since")]
    pub since: String,
}

/// A `mapping-conn@D` channel's extra data: the mapping it belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnOpen {
    #[serde(rename = "Id")]
    pub id: String,
}

/// Why a request failed (§4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Code {
    #[serde(rename = "denied")]
    Denied,
    #[serde(rename = "duplicate")]
    Duplicate,
    #[serde(rename = "not-found")]
    NotFound,
    #[serde(rename = "limit")]
    Limit,
    #[serde(rename = "rate")]
    Rate,
    #[serde(rename = "invalid")]
    Invalid,
    #[serde(rename = "bind-failed")]
    BindFailed,
    #[serde(rename = "unsupported")]
    Unsupported,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::Denied => "denied",
            Code::Duplicate => "duplicate",
            Code::NotFound => "not-found",
            Code::Limit => "limit",
            Code::Rate => "rate",
            Code::Invalid => "invalid",
            Code::BindFailed => "bind-failed",
            Code::Unsupported => "unsupported",
        }
    }
}

/// A failure reply's payload: `{"Code":"denied","Text":"…"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    #[serde(rename = "Code")]
    pub code: Code,
    #[serde(rename = "Text")]
    pub text: String,
}

impl Refusal {
    pub fn new(code: Code, text: impl Into<String>) -> Refusal {
        Refusal {
            code,
            text: text.into(),
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("serialises")
    }
}

/// Read a request payload: at most [`MAX_PAYLOAD`] bytes of the expected JSON object.
pub fn parse_request<T: DeserializeOwned>(payload: &[u8]) -> Result<T, Refusal> {
    if payload.len() > MAX_PAYLOAD {
        return Err(Refusal::new(
            Code::Invalid,
            format!("request payload over {MAX_PAYLOAD} bytes"),
        ));
    }
    serde_json::from_slice(payload).map_err(|e| Refusal::new(Code::Invalid, e.to_string()))
}

/// A mapping id: 1 to 64 of `[A-Za-z0-9._-]`.
pub fn validate_id(id: &str) -> Result<(), Refusal> {
    let ok = (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if ok {
        Ok(())
    } else {
        Err(Refusal::new(
            Code::Invalid,
            format!("invalid mapping id {id:?}: expected 1 to 64 of A-Z a-z 0-9 . _ -"),
        ))
    }
}

/// A token bucket: it starts full at the rate's burst and refills at the rate.
#[derive(Debug, Clone)]
pub struct TokenBucket {
    tokens: f64,
    burst: f64,
    per_token: Duration,
    last: Instant,
}

impl TokenBucket {
    pub fn new(rate: Rate, now: Instant) -> TokenBucket {
        let burst = f64::from(rate.burst());
        TokenBucket {
            tokens: burst,
            burst,
            per_token: rate.per / rate.count,
            last: now,
        }
    }

    /// Take a token at `now`, if there is one.
    pub fn take(&mut self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.last);
        self.tokens =
            (self.tokens + elapsed.as_secs_f64() / self.per_token.as_secs_f64()).min(self.burst);
        self.last = self.last.max(now);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}
