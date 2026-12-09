//! Key and TLS material that is read again when its files change (crs-3j2z): the client only
//! uses it to connect, so it is checked at the start of each connection attempt. A new
//! attempt, a reconnect included, uses what the files hold then; one that does not load is
//! logged and the previous material stays.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use chisel_core::log::Logger;

use crate::log::info;

/// What identifies a file's content: its resolved path (a retargeted symlink changes it), inode,
/// size and modification time. `None` when it cannot be read.
type Stamp = Option<(PathBuf, u64, u64, Option<SystemTime>)>;

fn stamp(path: &str) -> Stamp {
    let real = std::fs::canonicalize(path).ok()?;
    let meta = std::fs::metadata(&real).ok()?;
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&meta);
    #[cfg(not(unix))]
    let inode = 0;
    Some((real, inode, meta.len(), meta.modified().ok()))
}

type Loader<T> = Box<dyn Fn() -> Result<Arc<T>, String> + Send + Sync>;

/// A value built from files, built again when they change.
pub(crate) struct Reloaded<T> {
    what: &'static str,
    files: Vec<String>,
    load: Loader<T>,
    state: Mutex<(Arc<T>, Vec<Stamp>)>,
    log: Logger,
}

impl<T> Reloaded<T> {
    /// Build `what` from `files` with `load`; `Err` is the fatal start-up message.
    pub fn new(
        what: &'static str,
        files: Vec<String>,
        log: Logger,
        load: impl Fn() -> Result<Arc<T>, String> + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let stamps = files.iter().map(|f| stamp(f)).collect();
        let value = load()?;
        Ok(Reloaded {
            what,
            files,
            load: Box::new(load),
            state: Mutex::new((value, stamps)),
            log,
        })
    }

    /// A value with no file behind it, which never changes.
    pub fn fixed(what: &'static str, value: Arc<T>, log: Logger) -> Self {
        Reloaded {
            what,
            files: Vec::new(),
            load: Box::new(|| Err("no file".into())),
            state: Mutex::new((value, Vec::new())),
            log,
        }
    }

    /// The value for the next connection attempt: built again first if a file changed since
    /// the last time. A file that does not load is logged once per change, and the previous
    /// value stays.
    pub fn current(&self) -> Arc<T> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let now: Vec<Stamp> = self.files.iter().map(|f| stamp(f)).collect();
        if now != state.1 {
            match (self.load)() {
                Ok(value) => {
                    info!(self.log, "Reloaded the client {}", self.what);
                    state.0 = value;
                }
                Err(e) => info!(self.log, "Failed to reload the client {}: {e}", self.what),
            }
            state.1 = now;
        }
        state.0.clone()
    }
}

impl<T> std::fmt::Debug for Reloaded<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reloaded")
            .field("what", &self.what)
            .field("files", &self.files)
            .finish_non_exhaustive()
    }
}
