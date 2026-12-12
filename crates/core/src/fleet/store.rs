//! The generation store of a node's pushed config (decision 0015 §8): each applied bundle is a
//! generation directory, `current` names the one in force, and every step that changes what a
//! restart loads is one `rename(2)`. Pure files: a server node and a client node keep it alike
//! (decision 0017).

use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde_json::{Map, Value};

/// The confirmed generations kept, the one in force included (0015 §8's `K`).
pub const KEEP: usize = 5;

/// A node's generation store, in its own directory.
#[derive(Debug)]
pub struct Store {
    dir: PathBuf,
    state: State,
}

/// What `current` says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    /// The generation in force; 0: none, the node's own files alone.
    pub current: u64,
    /// The highest generation ever swapped in, rolled back or not: a bundle must be newer.
    pub high: u64,
    /// The generation in force waits for a confirm, and rolls back to `prev` without one.
    pub unconfirmed: Option<Unconfirmed>,
}

/// An apply's confirm window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unconfirmed {
    pub prev: u64,
    pub until: Timestamp,
    /// The identity whose session may confirm.
    pub by: String,
}

/// One generation: the pushed config it put in force, and how it came to be.
#[derive(Debug, Clone, PartialEq)]
pub struct Generation {
    pub seq: u64,
    /// The bundle's hash, or a rollback's own digest: the next bundle's `prev`.
    pub hash: String,
    pub kind: Kind,
    /// The identity that applied it.
    pub by: String,
    pub signers: Vec<String>,
    pub applied: Timestamp,
    /// The pushed config in force, in a bundle's shape.
    pub config: Map<String, Value>,
    /// The signed bundle document; `None` for a rollback.
    pub bundle: Option<String>,
}

/// How a generation came to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Apply,
    Rollback,
}

/// An unconfirmed generation undone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RolledBack {
    pub from: u64,
    pub to: u64,
}

/// A verified bundle held for the local operator (`apply: "local-approval"`, 0015 §7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub seq: u64,
    pub hash: String,
    /// The identity that sent it.
    pub by: String,
    pub bundle: String,
    pub confirm_secs: u64,
}

impl Store {
    /// Open the store in `dir`, making it if need be, and bring it to a consistent state: what
    /// a step cut short left behind is removed, and a generation still waiting for its confirm
    /// is rolled back (0015 §8: a window that has expired), which the answer reports.
    pub fn open(dir: impl AsRef<Path>) -> Result<(Store, Option<RolledBack>), String> {
        let store = Store {
            dir: dir.as_ref().to_owned(),
            state: State::default(),
        };
        Ok((store, None))
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// Generation `seq`, if the store keeps it; never for 0.
    pub fn get(&self, _seq: u64) -> Result<Option<Generation>, String> {
        Ok(None)
    }

    /// The generation in force; `None` at 0.
    pub fn current(&self) -> Result<Option<Generation>, String> {
        self.get(self.state.current)
    }

    /// The generations kept, oldest first.
    pub fn generations(&self) -> Result<Vec<u64>, String> {
        Ok(Vec::new())
    }

    /// The generation a rollback returns to: the newest kept before the one in force, or 0 when
    /// none is; `None` at 0, where there is nothing to roll back.
    pub fn previous(&self) -> Result<Option<u64>, String> {
        Ok(None)
    }

    /// 0015 §8 step 3: write `generation` as a directory of its own. Until [`Store::swap`]
    /// names it, a restart neither loads nor keeps it.
    pub fn build(&self, _generation: &Generation) -> Result<(), String> {
        Err("not built".into())
    }

    /// 0015 §8 step 4, on disk: put the built generation `seq` in force, unconfirmed until
    /// `until`, for `by` to confirm.
    pub fn swap(&mut self, _seq: u64, _until: Timestamp, _by: &str) -> Result<(), String> {
        Err("not built".into())
    }

    /// Keep the unconfirmed generation, and forget all but the last [`KEEP`]. Answers it.
    pub fn confirm(&mut self) -> Result<u64, String> {
        Err("not built".into())
    }

    /// Undo the unconfirmed generation: the previous one is in force again, and the undone
    /// one is forgotten.
    pub fn roll_back(&mut self) -> Result<RolledBack, String> {
        Err("not built".into())
    }

    /// Hold `pending` for the local operator, replacing what was held.
    pub fn hold(&self, _pending: &Pending) -> Result<(), String> {
        Err("not built".into())
    }

    /// What is held for the local operator.
    pub fn pending(&self) -> Result<Option<Pending>, String> {
        Ok(None)
    }

    /// Forget what is held.
    pub fn release(&self) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
