//! Counters an extension keeps (decision 0016 §7, open question 4): the process reports them
//! with its stats on SIGUSR2.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use super::is_identifier;

/// The most counters one extension may name.
const MAX: usize = 32;

/// Every live extension's counters in this process: SIGUSR2 is the process's, not a server's.
static ALL: Mutex<Vec<Weak<Counters>>> = Mutex::new(Vec::new());

/// A count that only grows. One that the host would not keep (a bad name, or the
/// extension's 33rd) takes additions and reports nothing.
#[derive(Debug, Clone, Default)]
pub struct Counter(Arc<AtomicU64>);

impl Counter {
    pub fn add(&self, n: u64) {
        self.0.fetch_add(n, Ordering::Relaxed);
    }
}

/// One extension's counters on one host, which holds them for as long as it lives.
#[doc(hidden)]
#[derive(Debug)]
pub struct Counters {
    extension: String,
    named: Mutex<BTreeMap<String, Counter>>,
}

impl Counters {
    pub fn register(extension: &str) -> Arc<Counters> {
        let counters = Arc::new(Counters {
            extension: extension.to_owned(),
            named: Mutex::default(),
        });
        let mut all = ALL.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|c| c.strong_count() > 0);
        all.push(Arc::downgrade(&counters));
        counters
    }

    pub(super) fn counter(&self, name: &str) -> Counter {
        let mut named = self.named.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(counter) = named.get(name) {
            return counter.clone();
        }
        let counter = Counter::default();
        if is_identifier(name) && named.len() < MAX {
            named.insert(name.to_owned(), counter.clone());
        }
        counter
    }

    /// `extension <name>: a=1 b=2`, or nothing before the first counter.
    fn line(&self) -> Option<String> {
        let named = self.named.lock().unwrap_or_else(PoisonError::into_inner);
        let counts: Vec<String> = named
            .iter()
            .map(|(name, c)| format!("{name}={}", c.0.load(Ordering::Relaxed)))
            .collect();
        (!counts.is_empty()).then(|| format!("extension {}: {}", self.extension, counts.join(" ")))
    }
}

/// A stats line for each live extension that has counted something.
pub(crate) fn report() -> Vec<String> {
    let all = ALL.lock().unwrap_or_else(PoisonError::into_inner);
    all.iter()
        .filter_map(Weak::upgrade)
        .filter_map(|c| c.line())
        .collect()
}
