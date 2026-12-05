//! Dynamic port mappings, client side (decision 0011 §8, §9): the embedding API's types and
//! the client's set of mappings, which it asks the server for over `mapping-*@D` requests.

use std::sync::Mutex;
use std::time::Duration;

use chisel_core::duration::format_duration;
use chisel_core::extensions::Extensions;
use chisel_core::log::Logger;
use chisel_core::mappings::wire::{
    self, AddReply, AddRequest, Code, Limits, Refusal, RemoveReply, RemoveRequest,
};
use chisel_core::remote::{Remote, decode_remote};
use russh::GlobalRequestReply;
use russh::client::Handle;

use crate::connect::Handler;

/// A wire message as JSON bytes.
macro_rules! json {
    ($value:expr) => {
        serde_json::to_vec(&$value).expect("serialises")
    };
}

/// A dynamic mapping to add: an id, unique per client, and one remote in chisel's syntax
/// (`R:127.0.0.1:20080:localhost:3000`, `5433:10.9.9.9:5432`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Mapping {
    /// 1 to 64 of `A-Z a-z 0-9 . _ -`.
    pub id: String,
    pub remote: String,
}

impl Mapping {
    pub fn new(id: impl Into<String>, remote: impl Into<String>) -> Mapping {
        Mapping {
            id: id.into(),
            remote: remote.into(),
        }
    }
}

/// A mapping as the client sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MappingStats {
    /// The mapping's id; `None` is kept for static remotes (decision 0010 §5).
    pub id: Option<String>,
    pub remote: String,
    pub state: MappingState,
    /// Where a reverse mapping's server listener is bound.
    pub bound: Option<String>,
}

/// Whether a mapping is in place.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MappingState {
    /// The server holds it.
    Active,
    /// The server does not hold it, for this reason (a re-add was refused, or the server
    /// tore it down). It is retried on the next reconnect.
    Failed(String),
}

/// The limits the server gave this identity's mappings (decision 0011 §2, §7).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MappingLimits {
    /// Mappings this identity may hold at once, across its sessions.
    pub max: u16,
    /// Adds and removes allowed, as `10/s` or `30/m`.
    pub rate: String,
}

/// Why a mapping operation failed (decision 0011 §4, §8).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MappingError {
    /// `mappings` is not agreed on the current connection, or there is none.
    NotNegotiated(String),
    /// The server's policy does not allow it.
    Denied(String),
    /// A mapping with this id exists.
    Duplicate,
    /// There is no mapping with this id.
    NotFound,
    /// The identity or the server holds as many mappings as it may.
    Limit,
    /// Over the identity's rate of adds and removes.
    RateLimited,
    /// The id, remote or request is malformed.
    Invalid(String),
    /// A listener could not be bound.
    BindFailed(String),
    /// Not supported (yet): UDP, a non-zero drain, or a remote that is no port mapping.
    Unsupported(String),
    /// The connection failed during the request.
    Connection(String),
}

impl std::fmt::Display for MappingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MappingError::NotNegotiated(m) => write!(f, "mappings not negotiated: {m}"),
            MappingError::Duplicate => f.write_str("a mapping with this id exists"),
            MappingError::NotFound => f.write_str("no mapping with this id"),
            MappingError::Limit => f.write_str("too many mappings"),
            MappingError::RateLimited => f.write_str("too many mapping changes: try again later"),
            MappingError::Denied(m)
            | MappingError::Invalid(m)
            | MappingError::BindFailed(m)
            | MappingError::Unsupported(m)
            | MappingError::Connection(m) => f.write_str(m),
        }
    }
}

impl From<Refusal> for MappingError {
    fn from(refusal: Refusal) -> MappingError {
        match refusal.code {
            Code::Denied => MappingError::Denied(refusal.text),
            Code::Duplicate => MappingError::Duplicate,
            Code::NotFound => MappingError::NotFound,
            Code::Limit => MappingError::Limit,
            Code::Rate => MappingError::RateLimited,
            Code::Invalid => MappingError::Invalid(refusal.text),
            Code::BindFailed => MappingError::BindFailed(refusal.text),
            Code::Unsupported => MappingError::Unsupported(refusal.text),
        }
    }
}

/// The limits in `agreed`, when `mappings` is agreed.
pub(crate) fn limits(agreed: &Extensions) -> Option<MappingLimits> {
    agreed.version(wire::CAPABILITY.name)?;
    let limits: Limits = agreed
        .data(wire::CAPABILITY.name)
        .and_then(|d| serde_json::from_value(d.clone()).ok())?;
    Some(MappingLimits {
        max: limits.max,
        rate: limits.rate,
    })
}

/// The client's mappings: the set it wants, in the order they were added, and the
/// connection's extension domain while `mappings` is agreed on it.
pub(crate) struct Mappings {
    log: Logger,
    /// One operation at a time, so the set follows the server's (§4).
    ops: tokio::sync::Mutex<()>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The wire-name domain of the current connection; `None` without `mappings` on it.
    domain: Option<String>,
    desired: Vec<Desired>,
}

struct Desired {
    id: String,
    text: String,
    remote: Remote,
    state: MappingState,
    bound: Option<String>,
}

impl Desired {
    fn stats(&self) -> MappingStats {
        MappingStats {
            id: Some(self.id.clone()),
            remote: self.text.clone(),
            state: self.state.clone(),
            bound: self.bound.clone(),
        }
    }
}

/// What a request needs: the connection, and its domain.
pub(crate) struct Link<'a> {
    pub session: &'a Handle<Handler>,
    pub domain: &'a str,
}

impl std::fmt::Debug for Mappings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mappings").finish_non_exhaustive()
    }
}

impl Mappings {
    pub fn new(log: Logger) -> Mappings {
        Mappings {
            log,
            ops: tokio::sync::Mutex::default(),
            state: Mutex::default(),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A connection came up with `agreed`; its domain names the requests and channels.
    pub fn connected(&self, agreed: &Extensions) {
        self.state().domain = limits(agreed)
            .is_some()
            .then(|| agreed.domain().map(str::to_owned))
            .flatten();
    }

    /// The connection went away.
    pub fn disconnected(&self) {
        self.state().domain = None;
    }

    /// The current connection's domain, if `mappings` is agreed on it.
    pub fn domain(&self) -> Option<String> {
        self.state().domain.clone()
    }

    pub fn list(&self) -> Vec<MappingStats> {
        self.state().desired.iter().map(Desired::stats).collect()
    }

    /// The local target of reverse mapping `id`, for a `mapping-conn@D` channel of type `typ`
    /// the server opened.
    pub fn reverse_target(&self, typ: &str, data: &[u8]) -> Option<String> {
        let state = self.state();
        let domain = state.domain.as_deref()?;
        if typ != wire::wire_name(wire::CONN, domain) {
            return None;
        }
        let open: wire::ConnOpen = wire::parse_request(data).ok()?;
        state
            .desired
            .iter()
            .find(|d| d.id == open.id && d.remote.reverse && d.state == MappingState::Active)
            .map(|d| d.remote.remote())
    }

    /// Whether `typ` is a `mapping-conn@D` channel of the current connection.
    pub fn is_conn(&self, typ: &str) -> bool {
        self.state()
            .domain
            .as_deref()
            .is_some_and(|d| typ == wire::wire_name(wire::CONN, d))
    }

    pub async fn add(&self, link: &Link<'_>, m: Mapping) -> Result<MappingStats, MappingError> {
        let _op = self.ops.lock().await;
        wire::validate_id(&m.id)?;
        let remote = decode_remote(&m.remote)
            .map_err(|e| MappingError::Invalid(format!("invalid remote {:?}: {e}", m.remote)))?;
        if self.state().desired.iter().any(|d| d.id == m.id) {
            return Err(MappingError::Duplicate);
        }
        let reply: AddReply = request(
            link,
            wire::ADD,
            json!(AddRequest {
                id: m.id.clone(),
                remote: m.remote.clone(),
                replace: false,
            }),
        )
        .await?;
        let desired = Desired {
            id: m.id,
            text: m.remote,
            remote,
            state: MappingState::Active,
            bound: reply.bound,
        };
        let stats = desired.stats();
        crate::log::info!(self.log, "Mapping {} added: {}", desired.id, desired.text);
        self.state().desired.push(desired);
        Ok(stats)
    }

    pub async fn remove(
        &self,
        link: &Link<'_>,
        id: &str,
        drain: Duration,
    ) -> Result<usize, MappingError> {
        let _op = self.ops.lock().await;
        let active = {
            let state = self.state();
            match state.desired.iter().find(|d| d.id == id) {
                None => return Err(MappingError::NotFound),
                Some(d) => d.state == MappingState::Active,
            }
        };
        let closed = if active {
            let reply: RemoveReply = request(
                link,
                wire::REMOVE,
                json!(RemoveRequest {
                    id: id.to_owned(),
                    drain: Some(format_duration(drain)),
                }),
            )
            .await?;
            reply.closed
        } else {
            0
        };
        self.state().desired.retain(|d| d.id != id);
        crate::log::info!(self.log, "Mapping {id} removed");
        Ok(closed)
    }
}

/// Send `op@D` with `payload`; the success reply, or the server's refusal.
async fn request<T: serde::de::DeserializeOwned>(
    link: &Link<'_>,
    op: &str,
    payload: Vec<u8>,
) -> Result<T, MappingError> {
    let reply = link
        .session
        .global_request(wire::wire_name(op, link.domain), &payload)
        .await
        .map_err(|e| MappingError::Connection(e.to_string()))?;
    match reply {
        GlobalRequestReply::Success(p) => serde_json::from_slice(&p)
            .map_err(|e| MappingError::Connection(format!("unreadable {op} reply: {e}"))),
        GlobalRequestReply::Failure(p) => Err(serde_json::from_slice::<Refusal>(&p)
            .map(MappingError::from)
            .unwrap_or_else(|e| MappingError::Connection(format!("unreadable {op} refusal: {e}")))),
    }
}
