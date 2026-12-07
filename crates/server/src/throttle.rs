//! Failed-login throttling (threat T-AUTH-1, B-204), an extension: Go chisel logs a failed
//! login and moves on, so a weak `--auth` password can be guessed online as fast as the network
//! allows. In extension mode each source address and each username backs off exponentially
//! after repeated failures, and one address may hold only so many unauthenticated connections.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

/// Failures tolerated per address or username before the delay starts.
pub const DEFAULT_FREE: u32 = 5;
/// Unauthenticated connections one address may hold open.
pub const DEFAULT_MAX_PENDING: usize = 32;
/// The delay after the first failure past the free ones; it doubles from there.
pub const BASE_DELAY: Duration = Duration::from_secs(1);
/// The longest delay, so a legitimate user is never kept out for long.
pub const MAX_DELAY: Duration = Duration::from_secs(30);
/// A source that stays quiet this long starts again from zero.
pub const QUIET: Duration = Duration::from_secs(600);

/// Usernames are keyed by their first bytes, so a flood of long names costs bounded memory.
const KEY_MAX: usize = 128;
/// Past this many tracked sources, stale entries are dropped on the next failure.
const PRUNE_AT: usize = 4096;

/// One source's run of failures.
#[derive(Clone, Copy)]
struct Streak {
    count: u32,
    last: Instant,
    until: Instant,
}

#[derive(Default)]
struct State {
    addrs: HashMap<IpAddr, Streak>,
    names: HashMap<String, Streak>,
    pending: HashMap<IpAddr, usize>,
}

/// The throttle's shared state.
pub struct Throttle {
    free: u32,
    max_pending: usize,
    state: Mutex<State>,
}

/// A held slot of the per-address cap on unauthenticated connections; dropping it frees it.
pub struct Pending {
    throttle: Arc<Throttle>,
    ip: IpAddr,
}

impl Drop for Pending {
    fn drop(&mut self) {
        let mut state = self.throttle.state.lock().unwrap();
        if let Some(held) = state.pending.get_mut(&self.ip) {
            *held -= 1;
            if *held == 0 {
                state.pending.remove(&self.ip);
            }
        }
    }
}

fn name_key(user: &str) -> String {
    user.chars().take(KEY_MAX).collect()
}

impl Streak {
    /// The streak at `now`, or none if its source has been quiet.
    fn live(self, now: Instant) -> Option<Streak> {
        (now.saturating_duration_since(self.last) <= QUIET).then_some(self)
    }

    /// One more failure at `now`, starting again after a quiet period.
    fn failed(streak: Option<Streak>, free: u32, now: Instant) -> Streak {
        let count = streak
            .and_then(|s| s.live(now))
            .map_or(0, |s| s.count)
            .saturating_add(1);
        Streak {
            count,
            last: now,
            until: now + backoff(count, free),
        }
    }
}

/// The wait after the `count`th failure in a row: none for the first `free` (and always none
/// when `free` is 0), then 1 s doubling up to [`MAX_DELAY`].
fn backoff(count: u32, free: u32) -> Duration {
    if free == 0 || count <= free {
        return Duration::ZERO;
    }
    let doublings = (count - free - 1).min(16);
    (BASE_DELAY * 2u32.pow(doublings)).min(MAX_DELAY)
}

impl Throttle {
    /// `free` failures are tolerated before backoff (0: no backoff); `max_pending` is the
    /// per-address cap (0: none).
    pub fn new(free: u32, max_pending: usize) -> Arc<Self> {
        Arc::new(Throttle {
            free,
            max_pending,
            state: Mutex::default(),
        })
    }

    /// How long an attempt by `user` from `ip` must wait at `now`: the longer of the address's
    /// and the username's remaining backoff.
    pub fn delay(&self, ip: Option<IpAddr>, user: &str, now: Instant) -> Duration {
        let state = self.state.lock().unwrap();
        let by_addr = ip.and_then(|ip| state.addrs.get(&ip));
        let by_name = state.names.get(&name_key(user));
        [by_addr, by_name]
            .into_iter()
            .flatten()
            .filter_map(|s| s.live(now))
            .map(|s| s.until.saturating_duration_since(now))
            .max()
            .unwrap_or_default()
    }

    /// Record a failed attempt against the address and the username.
    pub fn failed(&self, ip: Option<IpAddr>, user: &str, now: Instant) {
        let mut state = self.state.lock().unwrap();
        if state.addrs.len() + state.names.len() > PRUNE_AT {
            state.addrs.retain(|_, s| s.live(now).is_some());
            state.names.retain(|_, s| s.live(now).is_some());
        }
        if let Some(ip) = ip {
            let streak = Streak::failed(state.addrs.get(&ip).copied(), self.free, now);
            state.addrs.insert(ip, streak);
        }
        let key = name_key(user);
        let streak = Streak::failed(state.names.get(&key).copied(), self.free, now);
        state.names.insert(key, streak);
    }

    /// Record a successful login: the address and the username start again from zero.
    pub fn succeeded(&self, ip: Option<IpAddr>, user: &str) {
        let mut state = self.state.lock().unwrap();
        if let Some(ip) = ip {
            state.addrs.remove(&ip);
        }
        state.names.remove(&name_key(user));
    }

    /// Take a slot for an unauthenticated connection from `ip`; `None` when the address is at
    /// its cap.
    pub fn admit(self: &Arc<Self>, ip: IpAddr) -> Option<Pending> {
        if self.max_pending > 0 {
            let mut state = self.state.lock().unwrap();
            let held = state.pending.entry(ip).or_default();
            if *held >= self.max_pending {
                return None;
            }
            *held += 1;
        }
        Some(Pending {
            throttle: self.clone(),
            ip,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(last: u8) -> Option<IpAddr> {
        Some(IpAddr::from([192, 0, 2, last]))
    }

    fn fail_n(t: &Throttle, ip: Option<IpAddr>, user: &str, n: u32, now: Instant) {
        for _ in 0..n {
            t.failed(ip, user, now);
        }
    }

    /// B-204: the free failures cost nothing, then each failure doubles the wait.
    #[tokio::test(start_paused = true)]
    async fn failures_past_the_free_ones_delay_the_next_attempt_exponentially() {
        let t = Throttle::new(3, 0);
        let now = Instant::now();
        fail_n(&t, ip(1), "bob", 3, now);
        assert_eq!(t.delay(ip(1), "bob", now), Duration::ZERO);
        t.failed(ip(1), "bob", now);
        assert_eq!(t.delay(ip(1), "bob", now), Duration::from_secs(1));
        t.failed(ip(1), "bob", now);
        assert_eq!(t.delay(ip(1), "bob", now), Duration::from_secs(2));
        t.failed(ip(1), "bob", now);
        assert_eq!(t.delay(ip(1), "bob", now), Duration::from_secs(4));
    }

    /// The wait counts down as time passes.
    #[tokio::test(start_paused = true)]
    async fn the_delay_runs_out() {
        let t = Throttle::new(1, 0);
        let now = Instant::now();
        fail_n(&t, ip(1), "bob", 2, now);
        assert_eq!(t.delay(ip(1), "bob", now), Duration::from_secs(1));
        let later = now + Duration::from_millis(400);
        assert_eq!(t.delay(ip(1), "bob", later), Duration::from_millis(600));
        assert_eq!(
            t.delay(ip(1), "bob", now + Duration::from_secs(1)),
            Duration::ZERO
        );
    }

    /// The wait never passes 30 s, however many failures.
    #[tokio::test(start_paused = true)]
    async fn the_delay_is_capped_at_thirty_seconds() {
        let t = Throttle::new(1, 0);
        let now = Instant::now();
        fail_n(&t, ip(1), "bob", 200, now);
        assert_eq!(t.delay(ip(1), "bob", now), MAX_DELAY);
    }

    /// A success starts the address and the username again from zero.
    #[tokio::test(start_paused = true)]
    async fn a_success_resets_the_count() {
        let t = Throttle::new(2, 0);
        let now = Instant::now();
        fail_n(&t, ip(1), "bob", 4, now);
        assert!(t.delay(ip(1), "bob", now) > Duration::ZERO);
        t.succeeded(ip(1), "bob");
        assert_eq!(t.delay(ip(1), "bob", now), Duration::ZERO);
        fail_n(&t, ip(1), "bob", 2, now);
        assert_eq!(
            t.delay(ip(1), "bob", now),
            Duration::ZERO,
            "counting restarted"
        );
    }

    /// A quiet period starts a source again from zero.
    #[tokio::test(start_paused = true)]
    async fn a_quiet_period_resets_the_count() {
        let t = Throttle::new(1, 0);
        let now = Instant::now();
        fail_n(&t, ip(1), "bob", 8, now);
        let later = now + QUIET + Duration::from_secs(1);
        assert_eq!(t.delay(ip(1), "bob", later), Duration::ZERO);
        t.failed(ip(1), "bob", later);
        assert_eq!(
            t.delay(ip(1), "bob", later),
            Duration::ZERO,
            "one failure is free again"
        );
    }

    /// Both an address and a username are throttled on their own: guessing one user from many
    /// addresses, and many users from one address, are both slowed.
    #[tokio::test(start_paused = true)]
    async fn addresses_and_usernames_back_off_independently() {
        let t = Throttle::new(2, 0);
        let now = Instant::now();
        fail_n(&t, ip(1), "bob", 4, now);
        assert!(t.delay(ip(1), "bob", now) > Duration::ZERO);
        assert!(
            t.delay(ip(2), "bob", now) > Duration::ZERO,
            "same username, other address"
        );
        assert!(
            t.delay(ip(1), "eve", now) > Duration::ZERO,
            "same address, other username"
        );
        assert_eq!(t.delay(ip(2), "eve", now), Duration::ZERO);
    }

    /// `free` 0 turns the backoff off.
    #[tokio::test(start_paused = true)]
    async fn zero_free_failures_disables_the_backoff() {
        let t = Throttle::new(0, 0);
        let now = Instant::now();
        fail_n(&t, ip(1), "bob", 50, now);
        assert_eq!(t.delay(ip(1), "bob", now), Duration::ZERO);
    }

    /// B-204: an address holding `max_pending` unauthenticated connections is refused the next,
    /// other addresses are not, and a freed slot is usable again.
    #[test]
    fn the_per_address_cap_refuses_the_next_connection() {
        let t = Throttle::new(5, 2);
        let a = IpAddr::from([192, 0, 2, 1]);
        let b = IpAddr::from([192, 0, 2, 2]);
        let first = t.admit(a).expect("first");
        let _second = t.admit(a).expect("second");
        assert!(t.admit(a).is_none(), "third from the same address");
        assert!(t.admit(b).is_some(), "another address is unaffected");
        drop(first);
        assert!(t.admit(a).is_some(), "a freed slot is usable");
    }

    /// `max_pending` 0 means no cap.
    #[test]
    fn zero_max_pending_is_no_cap() {
        let t = Throttle::new(5, 0);
        let a = IpAddr::from([192, 0, 2, 1]);
        let held: Vec<_> = (0..100).map(|_| t.admit(a)).collect();
        assert!(held.iter().all(Option::is_some));
    }
}
