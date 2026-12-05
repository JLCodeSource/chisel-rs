//! Dynamic port mappings, server side (decision 0011 §2, §4, §5, §7): the server-wide
//! [`Hub`] and the per-session mapping table.

use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chisel_core::log::Logger;
use chisel_core::mappings::wire::{
    self, AddReply, AddRequest, Code, ConnOpen, ListReply, ListRequest, Listed, Refusal,
    RemoveReply, RemoveRequest,
};
use chisel_core::mappings::{MappingPolicy, Proto};
use chisel_core::remote::{Remote, decode_remote};
use chisel_tunnel::ssh::prohibited;
use chisel_tunnel::stats::{Unopened, pipe, pipe_remote};
use russh::Channel;
use russh::server::{self, ChannelOpenHandle, GlobalRequestReply, Msg};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use crate::audit::{AuditFile, Event, Op, Outcome};
use crate::identities::{Identities, Principal};
use crate::log::{debug, info};

/// The server's mapping settings (`--mappings-*`).
#[derive(Debug)]
pub struct Settings {
    /// `--mappings-max`: dynamic mappings across all sessions.
    #[allow(dead_code)] // Enforced with the other limits (0011 §7).
    pub max: usize,
    /// `--mappings-allow-privileged`: rules' port ranges include ports below 1024.
    pub allow_privileged: bool,
    /// `--mappings-audit`.
    pub audit: Option<AuditFile>,
}

/// `--mappings-max`'s default (§7).
pub const DEFAULT_MAX: usize = 1024;

/// What every session's mappings share: the settings, and the counts and rates that span
/// sessions. `None` in the server's options when mappings are off.
#[derive(Debug)]
pub struct Hub {
    settings: Settings,
}

impl Hub {
    pub fn new(settings: Settings) -> Hub {
        Hub { settings }
    }
}

/// The identity's mapping permission, read live from the identities index (0006 §8).
pub fn policy(ids: &crate::identities::Identities, name: &str) -> Option<MappingPolicy> {
    ids.get(name).and_then(|i| i.mappings)
}

/// One session's dynamic mappings: its table, and how it reaches the client. Dropping it
/// (the session ended) aborts every listener and connection of its mappings.
pub struct SessionMappings {
    hub: Arc<Hub>,
    ids: Arc<Identities>,
    principal: Principal,
    link: Link,
    table: Arc<Mutex<Table>>,
}

/// How a session's mappings reach its client, and how they log.
pub struct Link {
    /// The session's number, for log lines.
    pub session: u32,
    pub log: Logger,
    pub handle: server::Handle,
    /// The session's extension domain, which names the requests and the channel.
    pub domain: String,
    /// `CHISEL_DIAL_TIMEOUT`, for forward mappings' dials.
    pub dial_timeout: Duration,
}

#[derive(Default)]
struct Table {
    entries: BTreeMap<String, Entry>,
    next_conn: u64,
}

/// A live mapping. Its id is the table's key.
struct Entry {
    /// The remote as the client wrote it.
    text: String,
    since: chrono::DateTime<chrono::Utc>,
    /// A reverse mapping's accept loop.
    listener: Option<JoinHandle<()>>,
    /// A forward mapping's registered destination, which its connections dial.
    forward: Option<(String, u16)>,
    /// The live connections, by number.
    conns: HashMap<u64, JoinHandle<()>>,
}

impl Entry {
    fn new(text: &str) -> Entry {
        Entry {
            text: text.to_owned(),
            since: chrono::Utc::now(),
            listener: None,
            forward: None,
            conns: HashMap::new(),
        }
    }
}

/// What a request did, for its reply, log line and audit record.
#[derive(Default)]
struct Done {
    id: Option<String>,
    remote: Option<String>,
}

/// A request's success: the reply payload and the detail its log line adds.
struct Success {
    reply: Vec<u8>,
    detail: Option<String>,
}

/// A wire message as JSON bytes.
macro_rules! json {
    ($value:expr) => {
        serde_json::to_vec(&$value).expect("serialises")
    };
}

impl SessionMappings {
    pub fn new(
        hub: Arc<Hub>,
        ids: Arc<Identities>,
        principal: Principal,
        link: Link,
    ) -> SessionMappings {
        SessionMappings {
            hub,
            ids,
            principal,
            link,
            table: Arc::default(),
        }
    }

    /// Serve `name` if it is one of this session's mapping requests (`<op>@<domain>`);
    /// `None` otherwise. Requests are served one at a time, in order (§4).
    pub async fn request(&self, name: &str, payload: &[u8]) -> Option<GlobalRequestReply> {
        let op = name
            .strip_suffix(self.link.domain.as_str())
            .and_then(|n| n.strip_suffix('@'))?;
        let mut done = Done::default();
        let (op, result) = match op {
            wire::ADD => (Op::Add, self.add(payload, &mut done).await),
            wire::REMOVE => (Op::Remove, self.remove(payload, &mut done).await),
            wire::LIST => (Op::List, self.list(payload)),
            _ => return None,
        };
        let outcome = match &result {
            Ok(success) => Outcome::Ok(success.detail.clone()),
            Err(refusal) => Outcome::Refused {
                code: refusal.code.as_str(),
                text: refusal.text.clone(),
            },
        };
        self.record(Event {
            session: u64::from(self.link.session),
            identity: self.principal.name.clone(),
            fingerprint: self.principal.fingerprint.clone(),
            op,
            id: done.id,
            remote: done.remote,
            outcome,
        });
        Some(match result {
            Ok(success) => GlobalRequestReply::Success(success.reply),
            Err(mut refusal) => {
                if refusal.code == Code::Denied {
                    refusal.text = format!("{} for {}", refusal.text, self.principal.name);
                }
                GlobalRequestReply::Failure(refusal.encode())
            }
        })
    }

    /// Log `event` at info and append it to the audit file.
    fn record(&self, event: Event) {
        info!(self.link.log, "session#{}: {event}", self.link.session);
        if let Some(audit) = &self.hub.settings.audit
            && let Err(e) = audit.append(&event, chrono::Utc::now())
        {
            info!(
                self.link.log,
                "Failed to write the mappings audit file: {e}"
            );
        }
    }

    fn table(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The identity's permission, live; gone means nothing is allowed.
    fn policy(&self) -> Result<MappingPolicy, Refusal> {
        policy(&self.ids, &self.principal.name)
            .ok_or_else(|| Refusal::new(Code::Denied, "identity has no mappings permission"))
    }

    async fn add(&self, payload: &[u8], done: &mut Done) -> Result<Success, Refusal> {
        let req: AddRequest = wire::parse_request(payload)?;
        done.id = Some(req.id.clone());
        done.remote = Some(req.remote.clone());
        wire::validate_id(&req.id)?;
        let remote = decode_remote(&req.remote).map_err(|e| {
            Refusal::new(
                Code::Invalid,
                format!("invalid remote {:?}: {e}", req.remote),
            )
        })?;
        mappable(&remote)?;
        let policy = self.policy()?;
        if self.table().entries.contains_key(&req.id) {
            return Err(Refusal::new(
                Code::Duplicate,
                format!("mapping {} exists", req.id),
            ));
        }
        if !remote.reverse {
            self.add_forward(&req, &remote, policy).await?;
            return Ok(Success {
                reply: json!(AddReply {
                    id: req.id,
                    bound: None,
                }),
                detail: None,
            });
        }
        let bound = self.add_reverse(&req, &remote, &policy).await?;
        Ok(Success {
            reply: json!(AddReply {
                id: req.id,
                bound: Some(bound.clone()),
            }),
            detail: Some(format!("bound {bound}")),
        })
    }

    /// Check a forward mapping's destination and register it. The client listens; the
    /// server dials the registered destination per `mapping-conn@D` channel.
    async fn add_forward(
        &self,
        req: &AddRequest,
        remote: &Remote,
        policy: MappingPolicy,
    ) -> Result<(), Refusal> {
        let port = remote
            .remote_port
            .parse::<u16>()
            .map_err(|_| Refusal::new(Code::Invalid, "invalid destination port"))?;
        let host = remote.remote_host.clone();
        self.check_forward(policy, &host, port).await?;
        let mut entry = Entry::new(&req.remote);
        entry.forward = Some((host, port));
        self.table().entries.insert(req.id.clone(), entry);
        Ok(())
    }

    /// The addresses `host:port` may be dialled at under `policy`: resolved once, off the
    /// runtime, and every one checked (§3).
    async fn check_forward(
        &self,
        policy: MappingPolicy,
        host: &str,
        port: u16,
    ) -> Result<Vec<IpAddr>, Refusal> {
        let allow_privileged = self.hub.settings.allow_privileged;
        let host = host.to_owned();
        tokio::task::spawn_blocking(move || {
            policy.check_forward(&host, port, Proto::Tcp, allow_privileged, |h| {
                (h, port)
                    .to_socket_addrs()
                    .map(|addrs| addrs.map(|a| a.ip()).collect())
            })
        })
        .await
        .map_err(|e| Refusal::new(Code::Denied, e.to_string()))?
        .map_err(|d| Refusal::new(Code::Denied, d.to_string()))
    }

    /// Whether `typ` is this session's mapping channel type.
    pub fn is_conn(&self, typ: &str) -> bool {
        typ.strip_suffix(self.link.domain.as_str())
            .and_then(|t| t.strip_suffix('@'))
            == Some(wire::CONN)
    }

    /// A client's `mapping-conn@D` channel for one connection of a forward mapping: check
    /// the registered destination against the live policy, dial a checked address, and
    /// serve the connection registered in the mapping's table.
    pub async fn open_conn(&self, channel: Channel<Msg>, data: &[u8], reply: ChannelOpenHandle) {
        let refuse = |why: String| {
            debug!(
                self.link.log,
                "session#{}: mapping-conn refused: {why}", self.link.session
            );
            prohibited(&why)
        };
        let id = match wire::parse_request::<ConnOpen>(data) {
            Ok(open) => open.id,
            Err(refusal) => return reply.reject(refuse(refusal.text)).await,
        };
        let forward = self
            .table()
            .entries
            .get(&id)
            .and_then(|e| e.forward.clone());
        let Some((host, port)) = forward else {
            return reply
                .reject(refuse(format!("no forward mapping {id}")))
                .await;
        };
        let checked = match self.policy() {
            Ok(policy) => self.check_forward(policy, &host, port).await,
            Err(refusal) => Err(refusal),
        };
        let addrs = match checked {
            Ok(addrs) => addrs,
            Err(refusal) => return reply.reject(refuse(refusal.text)).await,
        };
        let dest = format!("{host}:{port}");
        let dst = match self.dial(&addrs, port).await {
            Ok(dst) => dst,
            Err(e) => {
                debug!(
                    self.link.log,
                    "session#{}: mapping {id}: Failed to dial {dest}: {e}", self.link.session
                );
                return reply
                    .reject(chisel_tunnel::tcp::connect_failed(&dest, &e))
                    .await;
            }
        };
        let reply = {
            let mut table = self.table();
            table.next_conn += 1;
            let n = table.next_conn;
            match table.entries.get_mut(&id) {
                Some(entry) => {
                    let table = self.table.clone();
                    entry.conns.insert(
                        n,
                        tokio::spawn(async move {
                            reply.accept().await;
                            let (mut channel, mut dst) = (channel.into_stream(), dst);
                            pipe(&mut channel, &mut dst).await;
                            forget(&table, &id, n);
                        }),
                    );
                    return;
                }
                None => reply,
            }
        };
        reply
            .reject(refuse(format!("mapping {id} was removed")))
            .await;
    }

    /// Dial the first of `addrs` that answers.
    async fn dial(&self, addrs: &[IpAddr], port: u16) -> std::io::Result<TcpStream> {
        let mut last = std::io::Error::other("no addresses");
        for ip in addrs {
            match chisel_tunnel::tcp::connect_within(
                SocketAddr::new(*ip, port),
                self.link.dial_timeout,
            )
            .await
            {
                Ok(conn) => return Ok(conn),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Check and bind a reverse mapping, then serve it; the bound address.
    async fn add_reverse(
        &self,
        req: &AddRequest,
        remote: &Remote,
        policy: &MappingPolicy,
    ) -> Result<String, Refusal> {
        let port = remote
            .local_port
            .parse::<u16>()
            .map_err(|_| Refusal::new(Code::Invalid, "invalid listen port"))?;
        policy
            .check_reverse(
                &remote.local_host,
                port,
                Proto::Tcp,
                self.hub.settings.allow_privileged,
            )
            .map_err(|d| Refusal::new(Code::Denied, d.to_string()))?;
        let listener = chisel_tunnel::listen::tcp(&remote.local())
            .await
            .map_err(|e| {
                Refusal::new(
                    Code::BindFailed,
                    format!("reverse listen on {} failed: {e}", remote.local()),
                )
            })?;
        let bound = listener
            .local_addr()
            .map(|a| a.to_string())
            .unwrap_or_else(|_| remote.local());
        let mut table = self.table();
        let mut entry = Entry::new(&req.remote);
        entry.listener = Some(tokio::spawn(self.accept_loop(listener, req.id.clone())));
        table.entries.insert(req.id.clone(), entry);
        Ok(bound)
    }

    /// Accept on a reverse mapping's listener: each connection is registered in the table
    /// before it is served, so a removal either closes it or never sees it accepted.
    fn accept_loop(
        &self,
        listener: TcpListener,
        id: String,
    ) -> impl Future<Output = ()> + Send + 'static {
        let table = self.table.clone();
        let handle = self.link.handle.clone();
        let typ = wire::wire_name(wire::CONN, &self.link.domain);
        let log = self.link.log.clone();
        let prefix = format!("session#{}: mapping {id}", self.link.session);
        async move {
            let open = json!(ConnOpen { id: id.clone() });
            loop {
                let Ok(conn) = chisel_tunnel::tcp::accept(&listener).await else {
                    return;
                };
                let mut guard = table.lock().unwrap_or_else(|e| e.into_inner());
                guard.next_conn += 1;
                let n = guard.next_conn;
                let Some(entry) = guard.entries.get_mut(&id) else {
                    return;
                };
                let serve = serve_reverse(
                    conn,
                    handle.clone(),
                    typ.clone(),
                    open.clone(),
                    log.clone(),
                    format!("{prefix}: conn#{n}"),
                );
                let table = table.clone();
                let id = id.clone();
                entry.conns.insert(
                    n,
                    tokio::spawn(async move {
                        serve.await;
                        forget(&table, &id, n);
                    }),
                );
            }
        }
    }

    async fn remove(&self, payload: &[u8], done: &mut Done) -> Result<Success, Refusal> {
        let req: RemoveRequest = wire::parse_request(payload)?;
        done.id = Some(req.id.clone());
        if let Some(drain) = &req.drain {
            let d = chisel_core::duration::parse_duration(drain).map_err(|e| {
                Refusal::new(Code::Invalid, format!("invalid drain {drain:?}: {e}"))
            })?;
            if !d.is_zero() {
                return Err(Refusal::new(
                    Code::Unsupported,
                    "draining is not supported yet: use a Drain of 0s",
                ));
            }
        }
        let entry = self
            .table()
            .entries
            .remove(&req.id)
            .ok_or_else(|| Refusal::new(Code::NotFound, format!("no mapping {}", req.id)))?;
        let closed = teardown(entry).await;
        Ok(Success {
            reply: json!(RemoveReply { id: req.id, closed }),
            detail: Some(format!("{closed} connections closed")),
        })
    }

    fn list(&self, payload: &[u8]) -> Result<Success, Refusal> {
        let ListRequest {} = wire::parse_request(payload)?;
        let mappings = self
            .table()
            .entries
            .iter()
            .map(|(id, e)| Listed {
                id: id.clone(),
                remote: e.text.clone(),
                conns: e.conns.len(),
                since: e.since.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            })
            .collect();
        Ok(Success {
            reply: json!(ListReply { mappings }),
            detail: None,
        })
    }
}

impl Drop for SessionMappings {
    fn drop(&mut self) {
        for entry in std::mem::take(&mut self.table().entries).into_values() {
            entry.listener.iter().for_each(JoinHandle::abort);
            entry.conns.values().for_each(JoinHandle::abort);
        }
    }
}

/// Close a removed mapping: its listener and every live connection, and wait until they
/// are gone (dropped, sockets closed) before returning the number of connections closed.
async fn teardown(entry: Entry) -> usize {
    let closed = entry.conns.len();
    let tasks: Vec<JoinHandle<()>> = entry
        .listener
        .into_iter()
        .chain(entry.conns.into_values())
        .collect();
    for task in &tasks {
        task.abort();
    }
    for task in tasks {
        let _ = task.await;
    }
    closed
}

/// A finished connection leaves its mapping's table.
fn forget(table: &Mutex<Table>, id: &str, n: u64) {
    let mut table = table.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = table.entries.get_mut(id) {
        entry.conns.remove(&n);
    }
}

/// Tunnel one accepted connection of a reverse mapping to the client over `typ`.
async fn serve_reverse(
    conn: TcpStream,
    handle: server::Handle,
    typ: String,
    open: Vec<u8>,
    log: Logger,
    name: String,
) {
    let opening = async move {
        handle
            .channel_open_custom(typ, &open)
            .await
            .map(|chan| chan.into_stream())
            .map_err(|e| Unopened::Refused(chisel_tunnel::open_error_text(&e)))
    };
    pipe_remote(
        conn,
        opening,
        |line| debug!(log, "{name}: {line}"),
        |line| info!(log, "{name}: {line}"),
    )
    .await;
}

/// v1 maps TCP port mappings only (§1; UDP arrives later).
fn mappable(remote: &Remote) -> Result<(), Refusal> {
    if remote.socks || remote.udpsocks || remote.stdio {
        return Err(Refusal::new(
            Code::Unsupported,
            "socks, udpsocks and stdio remotes are not port mappings",
        ));
    }
    if remote.local_proto == "udp" || remote.remote_proto == "udp" {
        return Err(Refusal::new(
            Code::Unsupported,
            "UDP mappings are not supported yet",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
