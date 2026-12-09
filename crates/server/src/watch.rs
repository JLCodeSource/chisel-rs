//! Watching a management file for changes (the authfile, the identities and policy files, the
//! consumers file, the TLS material): one watcher for all of them.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Events closer together than this are collapsed into one reload (`users.go:126`).
pub(crate) const DEBOUNCE: Duration = Duration::from_millis(100);

/// Call `reload` whenever the file at `path` changes, until the task is dropped: the watcher of
/// every management file.
///
/// Go watches the parent directory with fsnotify and reconciles the resolved symlink
/// every second (`users.go:111-198`). Polling the resolved path's identity every
/// [`DEBOUNCE`] sees the same changes (in-place writes, rename-over, symlink swaps)
/// with no platform watcher, and a reload follows once the file has stopped changing.
///
/// The baseline is read here, when the watcher is made, not on the task's first poll: the
/// server makes it before logging `Listening`, so a change made after that is never taken
/// for the baseline (crs-ocy4).
pub(crate) fn watch_file(
    path: String,
    reload: impl Fn() + Send + 'static,
) -> impl Future<Output = ()> + Send + 'static {
    let mut seen = file_identity(Path::new(&path));
    async move {
        let mut pending = false;
        let mut tick = tokio::time::interval(DEBOUNCE);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let now = file_identity(Path::new(&path));
            if now != seen {
                seen = now;
                pending = true;
            } else if std::mem::take(&mut pending) {
                reload();
            }
        }
    }
}

/// What identifies the file's current content: its resolved path (a retargeted symlink
/// changes it), inode, size and modification time. `None` when it cannot be read.
type Identity = (PathBuf, u64, u64, Option<SystemTime>);

fn file_identity(path: &Path) -> Option<Identity> {
    let real = std::fs::canonicalize(path).ok()?;
    let meta = std::fs::metadata(&real).ok()?;
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&meta);
    #[cfg(not(unix))]
    let inode = 0;
    Some((real, inode, meta.len(), meta.modified().ok()))
}
