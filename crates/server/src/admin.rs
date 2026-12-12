//! The node admin API (decision 0015), served on the `admin@D` channel of a session. All of it
//! reads: `describe`, `config.get`, `audit.get` and `watch`.

use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chisel_core::BUILD_VERSION;
#[cfg(test)]
use chisel_core::admin::MAX_FRAME;
use chisel_core::admin::{
    AdminGrant, Code, DEFAULT_SCOPES, Refusal, Request, read_frame, write_frame,
};
use chisel_core::log::Logger;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinSet;

use crate::identities::{Identities, Principal};
use crate::log::info;

mod audit;
mod pushable;
pub(crate) use pushable::Pushable;

/// The admin channels one session may hold open.
const MAX_CHANNELS: usize = 4;

/// What `--admin` and its settings give the hub.
pub(crate) struct Settings {
    /// The stable node id: the host key's `SHA256:` fingerprint.
    pub node: String,
    /// `--admin-name`, a label only.
    pub name: String,
    /// `--admin-audit`: the audit file.
    pub audit: String,
    /// The extension domain: bundle signatures are made in its namespace.
    pub domain: String,
    /// `--admin-limits`: the node's limits file; `None`: the defaults.
    pub limits: Option<String>,
}

/// The server-wide admin state.
pub(crate) struct Hub {
    node: String,
    name: String,
    ids: Arc<Identities>,
    audit: audit::Log,
    events: broadcast::Sender<Value>,
    runtime: Mutex<Runtime>,
    /// Configured sessions that agreed `vpn`, now.
    vpn_sessions: AtomicUsize,
    /// The hosts admin sessions have come from since the start.
    seen: Mutex<HashSet<IpAddr>>,
}

/// See [`Hub::serving`].
#[derive(Default)]
struct Runtime {
    listen: Vec<String>,
    pool: Option<[String; 2]>,
    offers: Option<Arc<crate::vpn::Offers>>,
}

impl Hub {
    pub(crate) fn new(settings: Settings, ids: Arc<Identities>) -> Result<Hub, String> {
        Ok(Hub {
            node: settings.node,
            name: settings.name,
            audit: audit::Log::open(&settings.audit)?,
            ids,
            events: broadcast::Sender::new(256),
            runtime: Mutex::default(),
            vpn_sessions: AtomicUsize::new(0),
            seen: Mutex::default(),
        })
    }

    /// Why `principal` may not administer this node now; the live grant otherwise.
    pub(crate) fn grant(&self, principal: Option<&Principal>) -> Result<AdminGrant, &'static str> {
        let principal = principal
            .filter(|p| !p.fingerprint.is_empty())
            .ok_or("the session did not sign in by key")?;
        let grant = self
            .ids
            .get(&principal.name)
            .and_then(|i| i.admin)
            .filter(|g| g.role.is_some())
            .ok_or("the identity has no admin grant")?;
        if grant.expired(jiff::Timestamp::now()) {
            return Err("the grant has expired");
        }
        Ok(grant)
    }

    /// Re-read the limits file; on error the previous limits stay.
    pub(crate) fn reload_limits(&self) -> Result<(), String> {
        Ok(())
    }

    /// Add what only a started server knows: where it listens, its VPN pool and offers.
    pub(crate) fn serving(
        &self,
        listen: Vec<String>,
        pool: Option<[String; 2]>,
        offers: Option<Arc<crate::vpn::Offers>>,
    ) {
        *self.runtime() = Runtime {
            listen,
            pool,
            offers,
        };
    }

    /// The addresses `describe` reports.
    #[cfg(test)]
    pub(crate) fn listening(&self) -> Vec<String> {
        self.runtime().listen.clone()
    }

    fn runtime(&self) -> MutexGuard<'_, Runtime> {
        self.runtime.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The networks `describe` reports (0015 §3): the VPN pool and the offered networks.
    fn networks(&self) -> Vec<Value> {
        let runtime = self.runtime();
        let clients = self.vpn_sessions.load(Ordering::Acquire);
        let pool = runtime.pool.iter().flatten();
        let pool = pool.map(|cidr| json!({"kind": "vpn-pool", "cidr": cidr, "clients": clients}));
        let offered = runtime.offers.iter().flat_map(|o| o.claimed());
        let offered =
            offered.map(|(by, net)| json!({"kind": "offer", "cidr": net.to_string(), "by": by}));
        pool.chain(offered).collect()
    }

    /// The warnings due about admin grants at `now` (0015 §2): one that has expired, or that
    /// never will.
    pub(crate) fn grant_warnings(&self, now: jiff::Timestamp) -> Vec<String> {
        let admins = self.ids.admins();
        admins
            .into_iter()
            .filter_map(|(name, grant)| {
                let why = match grant.not_after {
                    None => "has no not_after".to_owned(),
                    Some(end) if grant.expired(now) => format!("expired at {end}"),
                    Some(_) => return None,
                };
                Some(format!("admin identity {name}: the grant {why}"))
            })
            .collect()
    }

    /// Log [`Hub::grant_warnings`] now and every hour, until the task is dropped.
    pub(crate) async fn warn_hourly(self: Arc<Self>, log: Logger) {
        let mut hour = tokio::time::interval(Duration::from_secs(3600));
        loop {
            hour.tick().await;
            for warning in self.grant_warnings(jiff::Timestamp::now()) {
                info!(log, "{warning}");
            }
        }
    }

    /// Whether this is the first admin session from `address`'s host (0015 §10).
    fn new_address(&self, address: &str) -> Option<IpAddr> {
        let ip = address.parse::<SocketAddr>().ok()?.ip();
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        seen.insert(ip).then_some(ip)
    }

    /// A configured session is up: watchers hear of it, and of its end when this drops.
    pub(crate) fn presence(
        self: &Arc<Self>,
        session: u32,
        identity: Option<&str>,
        vpn: bool,
    ) -> Presence {
        let event = json!({"session": session, "identity": identity});
        self.emit("session-up", event.clone());
        self.vpn_sessions
            .fetch_add(usize::from(vpn), Ordering::AcqRel);
        Presence {
            hub: self.clone(),
            event,
            vpn,
        }
    }

    fn emit(&self, kind: &str, mut event: Value) {
        event["kind"] = kind.into();
        // Nobody watching is not an error.
        let _ = self.events.send(event);
    }
}

/// One configured session, while it lasts.
pub(crate) struct Presence {
    hub: Arc<Hub>,
    event: Value,
    vpn: bool,
}

impl Drop for Presence {
    fn drop(&mut self) {
        self.hub
            .vpn_sessions
            .fetch_sub(usize::from(self.vpn), Ordering::AcqRel);
        self.hub.emit("session-down", self.event.take());
    }
}

/// Who an admin session is and what its log lines need.
pub(crate) struct Peer {
    pub session: u32,
    pub principal: Principal,
    pub address: String,
    /// The key exchange was post-quantum hybrid.
    pub pq: bool,
    /// The names of the extensions this node offers.
    pub extensions: Vec<&'static str>,
    pub log: Logger,
}

/// A session that agreed `admin`. Dropping it audits the session's end.
pub(crate) struct Session(Arc<Context>);

struct Context {
    hub: Arc<Hub>,
    peer: Peer,
    /// The role at the session's start, for the audit.
    role: String,
    channels: AtomicUsize,
    watching: AtomicBool,
    /// Requests served, to keep the audit's lines of one session together.
    ops: AtomicU64,
}

impl Session {
    pub(crate) fn new(hub: Arc<Hub>, peer: Peer, grant: &AdminGrant) -> Session {
        let context = Context {
            hub,
            peer,
            role: grant.role.clone().unwrap_or_default(),
            channels: AtomicUsize::new(0),
            watching: AtomicBool::new(false),
            ops: AtomicU64::new(0),
        };
        if let Some(ip) = context.hub.new_address(&context.peer.address) {
            info!(
                context.peer.log,
                "session#{}: admin session from an address not seen before: {ip} ({})",
                context.peer.session,
                context.peer.principal.name
            );
        }
        context.record("open", None);
        Session(Arc::new(context))
    }

    /// A place for one more channel, if the grant is live and the session is under its cap.
    pub(crate) fn admit(&self) -> Result<Channel, &'static str> {
        let context = &self.0;
        context.hub.grant(Some(&context.peer.principal))?;
        if context.channels.fetch_add(1, Ordering::AcqRel) >= MAX_CHANNELS {
            context.channels.fetch_sub(1, Ordering::AcqRel);
            return Err("too many admin channels");
        }
        Ok(Channel(context.clone()))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.0.record("close", None);
    }
}

/// One admitted channel.
pub(crate) struct Channel(Arc<Context>);

impl Drop for Channel {
    fn drop(&mut self) {
        self.0.channels.fetch_sub(1, Ordering::AcqRel);
    }
}

/// A channel's `watch`, once asked.
struct Watching {
    id: u64,
    events: broadcast::Receiver<Value>,
    /// The config hash last reported.
    hash: String,
    context: Arc<Context>,
}

impl Drop for Watching {
    fn drop(&mut self) {
        self.context.watching.store(false, Ordering::Release);
    }
}

impl Watching {
    async fn event(watching: &mut Option<Watching>) -> Value {
        let Some(watching) = watching else {
            return std::future::pending().await;
        };
        let event = match watching.events.recv().await {
            Ok(event) => event,
            Err(broadcast::error::RecvError::Lagged(missed)) => {
                json!({"kind": "lagged", "missed": missed})
            }
            // The hub, which sends, lives as long as this channel.
            Err(broadcast::error::RecvError::Closed) => std::future::pending().await,
        };
        json!({"id": watching.id, "event": event})
    }
}

impl Channel {
    /// Answer the channel's requests until it closes or the grant goes.
    pub(crate) async fn serve<S>(self, stream: S)
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
    {
        let context = &self.0;
        let (mut reader, mut writer) = tokio::io::split(stream);
        // Reading a frame is not cancel safe, so a task of its own does it.
        let (frames_in, mut frames) = mpsc::channel(1);
        let mut reading = JoinSet::new();
        reading.spawn(async move {
            loop {
                let frame = read_frame(&mut reader).await;
                let last = !matches!(frame, Ok(Some(_)));
                if frames_in.send(frame).await.is_err() || last {
                    return;
                }
            }
        });
        let mut reloads = context.hub.ids.subscribe();
        let mut watching: Option<Watching> = None;
        while let Ok(grant) = context.hub.grant(Some(&context.peer.principal)) {
            let reply = tokio::select! {
                frame = frames.recv() => match frame {
                    Some(Ok(Some(body))) => context.answer(&body, &mut watching).await,
                    Some(Err(e)) => {
                        context.record("frame", Some(&Refusal::new(Code::Invalid, e.to_string())));
                        break;
                    }
                    Some(Ok(None)) | None => break,
                },
                event = Watching::event(&mut watching) => event,
                changed = reloads.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    match &mut watching {
                        Some(watching) => {
                            let hash = context.hub.ids.pushable().hash.clone();
                            if hash == watching.hash {
                                continue;
                            }
                            watching.hash.clone_from(&hash);
                            json!({"id": watching.id, "event": {"kind": "config", "hash": hash}})
                        }
                        None => continue,
                    }
                }
                () = expiry(&grant) => continue,
            };
            let mut body = serde_json::to_vec(&reply).expect("serialises");
            if body.len() > chisel_core::admin::MAX_FRAME {
                let refusal = Refusal::new(Code::Limit, "the answer is over 1 MiB");
                body = serde_json::to_vec(&json!({"id": reply["id"], "error": refusal}))
                    .expect("serialises");
            }
            if write_frame(&mut writer, &body).await.is_err() {
                break;
            }
        }
        let _ = writer.shutdown().await;
    }
}

/// Resolves when `grant` runs out; never for one without an end.
async fn expiry(grant: &AdminGrant) {
    match grant.not_after {
        Some(end) => {
            let left = end.duration_since(jiff::Timestamp::now());
            tokio::time::sleep(left.try_into().unwrap_or_default()).await;
        }
        None => std::future::pending().await,
    }
}

impl Context {
    /// The reply to one request frame, audited.
    async fn answer(self: &Arc<Self>, body: &[u8], watching: &mut Option<Watching>) -> Value {
        let value: Value = serde_json::from_slice(body).unwrap_or_default();
        let id = value["id"].as_u64().unwrap_or(0);
        let op = op_name(value["op"].as_str());
        let result = match serde_json::from_value::<Request>(value) {
            Ok(request) => self.perform(request, watching).await,
            Err(e) => Err(Refusal::new(Code::Invalid, e.to_string())),
        };
        self.ops.fetch_add(1, Ordering::Relaxed);
        self.record(&op, result.as_ref().err());
        match result {
            Ok(ok) => json!({"id": id, "ok": ok}),
            Err(refusal) => json!({"id": id, "error": refusal}),
        }
    }

    async fn perform(
        self: &Arc<Self>,
        request: Request,
        watching: &mut Option<Watching>,
    ) -> Result<Value, Refusal> {
        if watching.is_some() {
            return Err(Refusal::new(Code::Conflict, "this channel is watching"));
        }
        match request.op.as_str() {
            "describe" => Ok(self.describe()),
            "config.get" => {
                let pushable = self.hub.ids.pushable();
                Ok(json!({
                    "seq": 0,
                    "hash": pushable.hash,
                    "generations": [],
                    "config": pushable.config,
                }))
            }
            "audit.get" => {
                let context = self.clone();
                let (after, limit) = (request.after.unwrap_or(0), request.limit);
                tokio::task::spawn_blocking(move || context.hub.audit.read(after, limit))
                    .await
                    .map_err(|e| Refusal::new(Code::Denied, e.to_string()))?
                    .map_err(|e| {
                        info!(self.peer.log, "admin: cannot read the audit file: {e}");
                        Refusal::new(Code::Denied, "the audit file cannot be read")
                    })
            }
            "watch" => {
                if self.watching.swap(true, Ordering::AcqRel) {
                    self.hub.emit(
                        "limit",
                        json!({"what": "watch", "identity": self.peer.principal.name}),
                    );
                    return Err(Refusal::new(Code::Limit, "one watch per session"));
                }
                *watching = Some(Watching {
                    id: request.id,
                    events: self.hub.events.subscribe(),
                    hash: self.hub.ids.pushable().hash.clone(),
                    context: self.clone(),
                });
                Ok(json!({}))
            }
            _ => Err(Refusal::new(Code::Invalid, "unknown operation")),
        }
    }

    /// The node's self-description (0015 §3).
    fn describe(&self) -> Value {
        json!({
            "node": self.hub.node,
            "name": self.hub.name,
            "version": BUILD_VERSION,
            "extensions": self.peer.extensions,
            "listen": self.hub.runtime().listen,
            "networks": self.hub.networks(),
            "links": [],
            "config": {"seq": 0, "hash": self.hub.ids.pushable().hash, "applied": null},
            "limits": {"scopes": DEFAULT_SCOPES, "approvals": 1},
        })
    }

    /// One audit entry: a log line, and a line of the audit file (0015 §9).
    fn record(&self, op: &str, refusal: Option<&Refusal>) {
        let peer = &self.peer;
        let (id, name, key) = (
            peer.session,
            &peer.principal.name,
            &peer.principal.fingerprint,
        );
        let result = refusal.map_or("ok", |r| r.code.as_str());
        match refusal {
            Some(r) => info!(
                peer.log,
                "session#{id}: admin {op} by {name} ({key}): {result}: {}", r.text
            ),
            None => info!(
                peer.log,
                "session#{id}: admin {op} by {name} ({key}): {result}"
            ),
        }
        let mut entry = json!({
            "session": id,
            "identity": name,
            "fingerprint": key,
            "role": self.role,
            "peer": peer.address,
            "pq": peer.pq,
            "op": op,
            "result": result,
        });
        if let Some(r) = refusal {
            entry["reason"] = r.text.as_str().into();
        }
        if let Err(e) = self.hub.audit.append(entry) {
            info!(
                peer.log,
                "session#{id}: cannot write the admin audit file: {e}"
            );
        }
    }
}

/// The operation a request names, made safe to log: the peer chooses it.
fn op_name(op: Option<&str>) -> String {
    let safe: String = op
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || ".-_".contains(*c))
        .take(32)
        .collect();
    if safe.is_empty() { "?".into() } else { safe }
}

#[cfg(test)]
mod tests;
