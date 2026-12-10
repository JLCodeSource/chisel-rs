//! What every session's mappings share (decision 0011 §7): the server's settings, and
//! the counts and rate buckets that span sessions.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::net::{IpAddr, ToSocketAddrs};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use chisel_core::log::Logger;
use chisel_core::mappings::Rate;
use chisel_core::mappings::wire::{Code, Refusal, TokenBucket};

use crate::audit::{AuditFile, Event, Op};
use crate::log::info;

/// The server's mapping settings (`--mappings-*`).
#[derive(Debug)]
pub struct Settings {
    /// `--mappings-max`: dynamic mappings across all sessions.
    pub max: usize,
    /// `--mappings-allow-privileged`: rules' port ranges include ports below 1024.
    pub allow_privileged: bool,
    /// `--mappings-audit`.
    pub audit: Option<std::sync::Arc<AuditFile>>,
    /// How forward mappings resolve a host name.
    pub resolve: Resolve,
}

/// A host-name resolver for forward mappings (§3): the system's, or a test's.
#[derive(Clone)]
pub struct Resolve(Arc<ResolveFn>);

type ResolveFn = dyn Fn(&str, u16) -> io::Result<Vec<IpAddr>> + Send + Sync;

impl Resolve {
    pub fn new(
        f: impl Fn(&str, u16) -> io::Result<Vec<IpAddr>> + Send + Sync + 'static,
    ) -> Resolve {
        Resolve(Arc::new(f))
    }

    /// The system resolver, in its order. It blocks.
    pub fn system() -> Resolve {
        Resolve::new(|host, port| {
            (host, port)
                .to_socket_addrs()
                .map(|addrs| addrs.map(|a| a.ip()).collect())
        })
    }

    pub fn resolve(&self, host: &str, port: u16) -> io::Result<Vec<IpAddr>> {
        (self.0)(host, port)
    }
}

impl fmt::Debug for Resolve {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Resolve")
    }
}

/// `--mappings-max`'s default (§7).
pub const DEFAULT_MAX: usize = 1024;

/// What every session's mappings share: the settings, and the counts and rates that span
/// sessions. `None` in the server's options when mappings are off.
#[derive(Debug)]
pub struct Hub {
    pub(super) settings: Settings,
    state: Mutex<HubState>,
}

#[derive(Debug, Default)]
struct HubState {
    /// Dynamic mappings held, in all.
    total: usize,
    /// Dynamic mappings held, by identity.
    held: HashMap<String, usize>,
    /// Rate buckets, by identity.
    buckets: HashMap<String, Buckets>,
}

/// One identity's buckets: adds and removes at its rate, lists at [`LIST_RATE`].
#[derive(Debug)]
struct Buckets {
    rate: Rate,
    change: TokenBucket,
    list: TokenBucket,
}

/// `mapping-list@D`'s own bucket (§7): 2/s, burst 4.
pub const LIST_RATE: Rate = Rate {
    count: 2,
    per: Duration::from_secs(1),
};

impl Hub {
    pub fn new(settings: Settings) -> Hub {
        Hub {
            settings,
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, HubState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Take a token for `identity`'s `op`; adds and removes go at `rate`.
    pub(super) fn take(&self, identity: &str, op: Op, rate: Rate) -> Result<(), Refusal> {
        let now = Instant::now();
        let mut state = self.state();
        let buckets = state
            .buckets
            .entry(identity.to_owned())
            .or_insert_with(|| Buckets {
                rate,
                change: TokenBucket::new(rate, now),
                list: TokenBucket::new(LIST_RATE, now),
            });
        if buckets.rate != rate {
            // A reload changed the identity's rate.
            buckets.rate = rate;
            buckets.change = TokenBucket::new(rate, now);
        }
        let (bucket, rate) = match op {
            Op::List => (&mut buckets.list, LIST_RATE),
            _ => (&mut buckets.change, rate),
        };
        if bucket.take(now) {
            Ok(())
        } else {
            Err(Refusal::new(
                Code::Rate,
                format!("{identity} is over its rate of {rate}"),
            ))
        }
    }

    /// Hold a place for one more of `identity`'s mappings, within its `max` and the
    /// server's.
    pub(super) fn reserve(&self, identity: &str, max: u16) -> Result<(), Refusal> {
        let mut state = self.state();
        let held = state.held.get(identity).copied().unwrap_or(0);
        if held >= usize::from(max) {
            return Err(Refusal::new(
                Code::Limit,
                format!("{identity} holds {held} of its {max} mappings"),
            ));
        }
        if state.total >= self.settings.max {
            return Err(Refusal::new(
                Code::Limit,
                format!(
                    "the server holds {} of its {} mappings",
                    state.total, self.settings.max
                ),
            ));
        }
        state.total += 1;
        *state.held.entry(identity.to_owned()).or_default() += 1;
        Ok(())
    }

    /// Give back `n` of `identity`'s places.
    pub(super) fn release(&self, identity: &str, n: usize) {
        let mut state = self.state();
        state.total = state.total.saturating_sub(n);
        if let Some(held) = state.held.get_mut(identity) {
            *held = held.saturating_sub(n);
            if *held == 0 {
                state.held.remove(identity);
            }
        }
    }

    /// Append `event` to the audit file, if there is one.
    pub(super) fn audit(&self, log: &Logger, event: &Event) {
        if let Some(audit) = &self.settings.audit
            && let Err(e) = audit.append(event, jiff::Timestamp::now())
        {
            info!(log, "Failed to write the mappings audit file: {e}");
        }
    }
}
