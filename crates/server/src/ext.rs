//! The extension API at run time (decision 0016 §3, §5): the enabled extensions join the
//! negotiation through `accept`, the dispatch gate routes only what a session agreed, and the
//! limits and the request deadline bound what an extension can take.
//!
//! Compiled only with the `ext` feature.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use chisel_core::ext::{
    AuditSink, BoxFuture, Capability, Counters, Decision, ExtChannel, PolicyStore, Principal,
    ServerExtension, SessionCtx, SessionFacts,
};
use chisel_core::extensions::{Answer, Offer};
use chisel_core::log::Logger;
use russh::server::{ChannelOpenHandle, GlobalRequestReply, Msg};
use russh::{Channel, ChannelOpenFailure};

use crate::log::info;

/// One enabled extension and its capability, read once at start.
struct Entry {
    ext: Arc<dyn ServerExtension>,
    cap: Capability,
    /// What its sessions count, for the stats.
    counters: Arc<Counters>,
}

/// The enabled extensions of a server and the limits that apply to all of them.
pub(crate) struct Host {
    entries: Vec<Entry>,
    /// How long `accept` and a global request handler may take (`extension_request_timeout`).
    request_timeout: Duration,
    /// Extension channels open across the server, against `max_channels`.
    channels: Arc<AtomicUsize>,
    max_channels: usize,
    /// Where the identities publish the extensions' policy sections (0016 §6).
    policy: Arc<PolicyStore>,
    /// Where every context's `audit` goes (0016 §7).
    audit: Option<Arc<dyn AuditSink>>,
}

impl Host {
    pub(crate) fn new(
        extensions: &[Arc<dyn ServerExtension>],
        request_timeout: Duration,
        max_channels: usize,
    ) -> Host {
        Host {
            entries: extensions
                .iter()
                .map(|ext| {
                    let cap = ext.capability();
                    Entry {
                        counters: Counters::register(cap.name()),
                        cap,
                        ext: ext.clone(),
                    }
                })
                .collect(),
            request_timeout,
            channels: Arc::default(),
            max_channels,
            policy: Arc::default(),
            audit: None,
        }
    }

    /// Hand every session's context the live sections in `policy`.
    #[must_use]
    pub(crate) fn with_policy(mut self, policy: Arc<PolicyStore>) -> Host {
        self.policy = policy;
        self
    }

    /// Hand every session's context `sink` to audit through.
    #[must_use]
    pub(crate) fn with_audit(mut self, sink: Arc<dyn AuditSink>) -> Host {
        self.audit = Some(sink);
        self
    }

    /// The context of `who`'s session for the extension `name` agreed at `version` (0 before
    /// then), reading `name`'s sections.
    pub(crate) fn context(&self, who: &Who, name: &str, version: u32) -> SessionCtx {
        let ctx = SessionCtx::new(
            who.id,
            who.principal.clone(),
            SessionFacts::new(who.peer, version).with_post_quantum(who.post_quantum),
        )
        .with_policy(self.policy.handle(name));
        let ctx = match self.entries.iter().find(|e| e.cap.name() == name) {
            Some(entry) => ctx.with_counters(entry.counters.clone()),
            None => ctx,
        };
        match &self.audit {
            Some(sink) => ctx.with_audit(sink.clone(), name),
            None => ctx,
        }
    }

    /// The enabled extensions' capabilities, as the negotiation lists them.
    pub(crate) fn capabilities(&self) -> Vec<chisel_core::extensions::Capability> {
        self.entries
            .iter()
            .map(|e| chisel_core::ext::negotiation_capability(&e.cap))
            .collect()
    }

    /// Whether `name` is an enabled extension's capability: the built-in selection leaves
    /// those to [`Host::negotiate`].
    pub(crate) fn owns(&self, name: &str) -> bool {
        self.entries.iter().any(|e| e.cap.name() == name)
    }

    /// Ask each offered extension to `accept`, and add the agreed ones to `answer` with their
    /// data. `domain` is the session's; an extension with wire names is not asked without one.
    /// An extension is asked once everything it `requires` is agreed.
    pub(crate) async fn negotiate(
        self: &Arc<Self>,
        who: &Who,
        offer: &Offer,
        domain: Option<&str>,
        answer: &mut Answer,
        log: &Logger,
    ) -> Session {
        let mut agreed = Vec::new();
        let mut pending: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| domain.is_some() || e.cap.wire_names().is_empty())
            .collect();
        // Each pass asks one extension whose requirements are agreed; what never becomes
        // ready is declined below.
        while let Some(at) = pending.iter().position(|e| {
            e.ext
                .requires()
                .iter()
                .all(|r| answer.accept.contains_key(*r))
        }) {
            let entry = pending.remove(at);
            let name = entry.cap.name();
            let Some(common) = common_versions(entry, offer) else {
                continue;
            };
            let asked = self.context(who, name, 0);
            let decision =
                tokio::time::timeout(self.request_timeout, entry.ext.accept(&asked, &common))
                    .await
                    .unwrap_or_else(|_| Decision::decline("accept timed out"));
            match decision {
                Decision::Accept { version, data } if common.contains(&version) => {
                    answer.accept.insert(name.to_owned(), version);
                    if let Some(data) = data {
                        answer.data.insert(name.to_owned(), data);
                    }
                    agreed.push(Agreed {
                        ext: entry.ext.clone(),
                        cap: entry.cap.clone(),
                        ctx: self.context(who, name, version),
                        channels: Arc::default(),
                    });
                }
                Decision::Accept { version, .. } => who.declined(
                    log,
                    name,
                    &format!("it agreed version {version}, which was not on offer"),
                ),
                Decision::Decline(reason) => who.declined(log, name, &reason),
                _ => who.declined(log, name, "unknown decision"),
            }
        }
        for entry in pending {
            if common_versions(entry, offer).is_some() {
                who.declined(log, entry.cap.name(), "a requirement was not agreed");
            }
        }
        Session {
            host: self.clone(),
            log: log.clone(),
            id: who.id,
            domain: domain.map(str::to_owned),
            agreed,
        }
    }
}

/// The versions both sides implement, in the client's order of offer; `None` when the client
/// did not offer the extension or none match.
fn common_versions(entry: &Entry, offer: &Offer) -> Option<Vec<u32>> {
    let offered = offer.offer.get(entry.cap.name())?;
    let common: Vec<u32> = offered
        .iter()
        .copied()
        .filter(|v| entry.cap.versions().contains(v))
        .collect();
    (!common.is_empty()).then_some(common)
}

/// Who a session is, for the contexts handed to extensions and for log lines.
pub(crate) struct Who {
    pub id: u32,
    pub principal: Option<Principal>,
    pub peer: Option<SocketAddr>,
    pub post_quantum: bool,
}

impl Who {
    /// Log that extension `name` is not agreed for this session, with the identity and key as
    /// the other audit lines show them.
    fn declined(&self, log: &Logger, name: &str, reason: &str) {
        let id = self.id;
        match &self.principal {
            Some(p) => info!(
                log,
                "session#{id}: extension {name} not agreed for {} (key {}): {reason}",
                p.identity(),
                p.fingerprint()
            ),
            None => info!(
                log,
                "session#{id}: extension {name} not agreed for a session without a key: {reason}"
            ),
        }
    }
}

/// An extension this session agreed.
struct Agreed {
    ext: Arc<dyn ServerExtension>,
    cap: Capability,
    ctx: SessionCtx,
    /// This session's open channels of this extension, against the capability's cap.
    channels: Arc<AtomicUsize>,
}

/// The extensions one session agreed: the dispatch gate (0016 §3). Dropped with the session.
pub(crate) struct Session {
    host: Arc<Host>,
    log: Logger,
    id: u32,
    domain: Option<String>,
    agreed: Vec<Agreed>,
}

impl Session {
    /// The agreed extension that owns the SSH name `wire` (`<local>@<session domain>`), and its
    /// local name. Nothing else is routed: an extension never sees what was not agreed, nor a
    /// name it did not declare, nor another domain.
    fn route<'a>(&'a self, wire: &'a str) -> Option<(&'a Agreed, &'a str)> {
        let (local, domain) = wire.split_once('@')?;
        if self.domain.as_deref() != Some(domain) {
            return None;
        }
        let agreed = self
            .agreed
            .iter()
            .find(|a| a.cap.wire_names().iter().any(|n| n == local))?;
        Some((agreed, local))
    }

    /// One log line about `ext`'s `local` name in this session.
    fn note(&self, ext: &str, local: &str, what: &str) {
        note(&self.log, self.id, ext, local, what);
    }

    /// Whether an agreed extension owns the channel type `typ`.
    pub(crate) fn owns(&self, typ: &str) -> bool {
        self.route(typ).is_some()
    }

    /// A global request for an agreed extension: its reply, or `None` when no agreed extension
    /// owns `name`. Over-sized payloads and replies fail; so does a handler past the deadline.
    pub(crate) async fn request(&self, name: &str, payload: &[u8]) -> Option<GlobalRequestReply> {
        let (agreed, local) = self.route(name)?;
        let ext = agreed.cap.name();
        let fail = |text: &str| Some(GlobalRequestReply::Failure(text.as_bytes().to_vec()));
        if payload.len() > agreed.cap.max_payload() {
            self.note(ext, local, "payload over the limit");
            return fail("payload too large");
        }
        let handled = tokio::time::timeout(
            self.host.request_timeout,
            agreed.ext.global_request(&agreed.ctx, local, payload),
        )
        .await;
        match handled {
            Err(_) => {
                self.note(ext, local, "timed out");
                fail("request timed out")
            }
            Ok(Err(refusal)) => {
                let detail = refusal.detail().unwrap_or(refusal.peer_message());
                self.note(ext, local, &format!("refused: {detail}"));
                fail(refusal.peer_message())
            }
            Ok(Ok(reply)) if reply.payload().len() > agreed.cap.max_payload() => {
                self.note(ext, local, "reply over the limit");
                fail("reply too large")
            }
            Ok(Ok(reply)) => Some(GlobalRequestReply::Success(reply.into_payload())),
        }
    }

    /// A channel open for an agreed extension (the caller checked [`Session::owns`]): reject
    /// it over a limit, else confirm it and return the job that runs the handler. The caller
    /// spawns the job, so it ends with the session.
    pub(crate) async fn open(
        &self,
        channel: Channel<Msg>,
        typ: &str,
        payload: &[u8],
        reply: ChannelOpenHandle,
    ) -> Option<BoxFuture<'static, ()>> {
        let (agreed, local) = self.route(typ)?;
        let ext = agreed.cap.name().to_owned();
        let slots = if payload.len() > agreed.cap.max_payload() {
            None
        } else {
            Slots::take(&agreed.channels, agreed.cap.max_channels(), &self.host)
        };
        let Some(slots) = slots else {
            self.note(&ext, local, "channel refused (limit)");
            reply.reject(ChannelOpenFailure::ResourceShortage).await;
            return None;
        };
        reply.accept().await;
        let (handler, ctx) = (agreed.ext.clone(), agreed.ctx.clone());
        let (local, payload) = (local.to_owned(), payload.to_vec());
        let (log, id) = (self.log.clone(), self.id);
        Some(Box::pin(async move {
            let _slots = slots;
            let stream = ExtChannel::new(channel.into_stream());
            if let Err(refusal) = handler.channel(&ctx, &local, &payload, stream).await {
                let detail = refusal.detail().unwrap_or(refusal.peer_message());
                note(&log, id, &ext, &local, &format!("channel ended: {detail}"));
            }
        }))
    }
}

fn note(log: &Logger, id: u32, ext: &str, local: &str, what: &str) {
    info!(log, "session#{id}: extension {ext}: {local}: {what}");
}

/// One counted place, given back on drop.
struct Slot(Arc<AtomicUsize>);

impl Slot {
    /// Count one more in `counter` if that stays within `max`.
    fn take(counter: &Arc<AtomicUsize>, max: usize) -> Option<Slot> {
        // A compare-exchange loop: `fetch_update` is deprecated and `try_update` is newer than
        // the MSRV.
        let mut n = counter.load(Ordering::Relaxed);
        loop {
            if n >= max {
                return None;
            }
            match counter.compare_exchange_weak(n, n + 1, Ordering::AcqRel, Ordering::Relaxed) {
                Ok(_) => return Some(Slot(counter.clone())),
                Err(current) => n = current,
            }
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// One channel's places in its session's and the server's counts.
struct Slots {
    _session: Slot,
    _server: Slot,
}

impl Slots {
    /// A place under both caps, or `None` (a place already taken is given back).
    fn take(session: &Arc<AtomicUsize>, session_max: usize, host: &Host) -> Option<Slots> {
        Some(Slots {
            _session: Slot::take(session, session_max)?,
            _server: Slot::take(&host.channels, host.max_channels)?,
        })
    }
}
