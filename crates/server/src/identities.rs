//! The server's key identity index: `--identities` (decision 0006 §2, §5), extension mode only.

use std::sync::{Arc, RwLock};

use chisel_core::identities::{Identity, fingerprint, parse_identities};
use chisel_core::log::Logger;
use russh::keys::PublicKey;
use tokio::sync::watch;

use crate::log::{debug, info};
use crate::users::{Users, unanchored, watch_file};

/// Who a key session authenticated as: the identity's name and the key's fingerprint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    pub name: String,
    pub fingerprint: String,
}

/// The live identities index, swapped whole by [`Identities::reload`].
#[derive(Debug)]
pub struct Identities {
    current: RwLock<Vec<Identity>>,
    path: String,
    /// The password users, for the shared-name warning.
    users: Arc<Users>,
    log: Logger,
    /// Bumped after every successful reload, so live sessions re-check their key (§5).
    generation: watch::Sender<u64>,
}

impl Identities {
    /// Read the file at `path`; `Err` is the fatal startup message.
    pub fn load(path: &str, users: Arc<Users>, log: Logger) -> Result<Identities, String> {
        info!(log, "Loading identities file {path}");
        let identities = Identities {
            current: RwLock::default(),
            path: path.to_owned(),
            users,
            log,
            generation: watch::Sender::new(0),
        };
        identities.reload()?;
        Ok(identities)
    }

    /// Re-read the file. On error the previous index stays (as for the authfile); on success
    /// subscribers are notified.
    pub fn reload(&self) -> Result<(), String> {
        let content = std::fs::read_to_string(&self.path)
            .map_err(|e| format!("Failed to read identities file: {}, error: {e}", self.path))?;
        let identities = parse_identities(&content).map_err(|e| e.to_string())?;
        let keys: usize = identities.iter().map(|i| i.keys.len()).sum();
        info!(self.log, "{} identities, {keys} keys", identities.len());
        for identity in &identities {
            for pattern in unanchored_remotes(identity) {
                info!(
                    self.log,
                    "identities: pattern {pattern:?} (identity {}) is unanchored and may \
                     match unintended addresses; anchor it with ^ and $",
                    identity.name
                );
            }
            if self.users.get(&identity.name).is_some() {
                info!(
                    self.log,
                    "name {:?} is both a password user and a key identity; they are separate",
                    identity.name
                );
            }
        }
        *self.current.write().unwrap_or_else(|e| e.into_inner()) = identities;
        self.generation.send_modify(|g| *g += 1);
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.read().is_empty()
    }

    /// The identity `key` authenticates as, if any.
    pub fn find(&self, key: &PublicKey) -> Option<Principal> {
        let fingerprint = fingerprint(key);
        self.owner(&fingerprint)
            .map(|name| Principal { name, fingerprint })
    }

    /// The name of the identity the key with `fingerprint` belongs to now.
    pub fn owner(&self, fingerprint: &str) -> Option<String> {
        self.read()
            .iter()
            .find(|i| i.keys.iter().any(|k| k.fingerprint == fingerprint))
            .map(|i| i.name.clone())
    }

    /// A copy of the identity named `name`, if any.
    pub fn get(&self, name: &str) -> Option<Identity> {
        self.read().iter().find(|i| i.name == name).cloned()
    }

    /// Changes whenever a reload succeeds.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.generation.subscribe()
    }

    /// Reload the file whenever it changes, until the task is dropped; the authfile's watcher.
    pub fn watch(self: Arc<Self>) -> impl Future<Output = ()> + Send + 'static {
        let path = self.path.clone();
        watch_file(path.clone(), move || match self.reload() {
            Ok(()) => debug!(
                self.log,
                "Identities file successfully reloaded from: {path}"
            ),
            Err(e) => info!(self.log, "Failed to reload the identities file: {e}"),
        })
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Vec<Identity>> {
        self.current.read().unwrap_or_else(|e| e.into_inner())
    }
}

/// The identity's remote patterns that are not anchored with `^…$`.
fn unanchored_remotes(identity: &Identity) -> impl Iterator<Item = &str> {
    identity
        .remotes
        .iter()
        .map(|p| p.source())
        .filter(|p| unanchored(p))
}

#[cfg(test)]
pub(crate) mod test_keys {
    //! Throwaway ed25519 keys, generated with `ssh-keygen -t ed25519` for these tests only.

    pub const ALICE: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIIaLqrg61J/Pc+UZJBwyUWikv/ME1kk5lZV2ybPFhIuS test-alice";
    pub const ALICE_FINGERPRINT: &str = "SHA256:dI+nx3aKOLMZ2YNAT7RpHcAJbdd+pQ+6+bTH3wZCkqg";
    pub const ALICE_PRIVATE: &str = "-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW
QyNTUxOQAAACCGi6q4OtSfz3PlGSQcMlFopL/zBNZJOZWVdsmzxYSLkgAAAJC0tc1ktLXN
ZAAAAAtzc2gtZWQyNTUxOQAAACCGi6q4OtSfz3PlGSQcMlFopL/zBNZJOZWVdsmzxYSLkg
AAAEA0c4HLaDCCZhOqBiWaUpjPtm71ZFQfixpx8fLYHp0xSYaLqrg61J/Pc+UZJBwyUWik
v/ME1kk5lZV2ybPFhIuSAAAACnRlc3QtYWxpY2UBAgM=
-----END OPENSSH PRIVATE KEY-----
";
    pub const CI: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIM4WgJQhdSozBGmCUQUYVUjSvJUSa1TzKKDLEU4+rGmA test-ci";
    pub const CI_FINGERPRINT: &str = "SHA256:phPuN9hvYeCP82Kw53XVw00wIRdi4hpnYOgRYJH+AXk";
    pub const CI_PRIVATE: &str = "-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW
QyNTUxOQAAACDOFoCUIXUqMwRpglEFGFVI0ryVEmtU8yigyxFOPqxpgAAAAJDpTFSW6UxU
lgAAAAtzc2gtZWQyNTUxOQAAACDOFoCUIXUqMwRpglEFGFVI0ryVEmtU8yigyxFOPqxpgA
AAAEB+XGM4ikhUxknVp42AiNcNVWRS65cozhnRrGOqFxYw1c4WgJQhdSozBGmCUQUYVUjS
vJUSa1TzKKDLEU4+rGmAAAAAB3Rlc3QtY2kBAgMEBQY=
-----END OPENSSH PRIVATE KEY-----
";
    pub const PHONE: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIPN6WNj6u5fz7m/LoOfHIlhVBzboYRegIPMlSOavaUbo test-phone";

    /// The public half of one of the private keys above.
    pub fn public(private: &str) -> russh::keys::PublicKey {
        russh::keys::PrivateKey::from_openssh(private)
            .unwrap()
            .public_key()
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::test_keys::*;
    use super::*;
    use std::sync::Mutex;

    /// A throwaway identities file holding `json`, removed on drop.
    pub(crate) struct File(pub std::path::PathBuf);

    impl File {
        pub fn new(tag: &str, json: &serde_json::Value) -> File {
            let path = std::env::temp_dir().join(format!(
                "chisel-identities-{tag}-{}.json",
                std::process::id()
            ));
            std::fs::write(&path, json.to_string()).unwrap();
            File(path)
        }

        pub fn rewrite(&self, content: &str) {
            std::fs::write(&self.0, content).unwrap();
        }

        pub fn path(&self) -> &str {
            self.0.to_str().unwrap()
        }
    }

    impl Drop for File {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// A logger whose info lines are collected.
    fn captured() -> (Logger, Arc<Mutex<Vec<String>>>) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = lines.clone();
        let log = Logger::new(
            "server",
            false,
            Some(chisel_core::log::LogSink::new(move |r| {
                sink.lock().unwrap().push(r.line())
            })),
        );
        (log, lines)
    }

    fn two_identities() -> serde_json::Value {
        serde_json::json!({
            "alice": {"keys": [ALICE, PHONE], "remotes": ["^0.0.0.0:3000$"]},
            "ci": {"keys": [CI], "remotes": ["*"]},
        })
    }

    #[test]
    fn load_logs_the_file_and_its_counts() {
        let file = File::new("counts", &two_identities());
        let (log, lines) = captured();
        let ids = Identities::load(file.path(), Arc::default(), log).unwrap();
        assert!(!ids.is_empty());
        assert_eq!(
            *lines.lock().unwrap(),
            [
                format!("server: Loading identities file {}", file.path()),
                "server: 2 identities, 3 keys".to_string(),
            ]
        );
    }

    #[test]
    fn keys_resolve_to_their_identity() {
        let file = File::new("find", &two_identities());
        let ids = Identities::load(file.path(), Arc::default(), crate::log::stderr()).unwrap();
        assert_eq!(
            ids.find(&public(ALICE_PRIVATE)),
            Some(Principal {
                name: "alice".into(),
                fingerprint: ALICE_FINGERPRINT.into(),
            })
        );
        assert_eq!(ids.owner(CI_FINGERPRINT).as_deref(), Some("ci"));
        assert!(ids.get("alice").unwrap().has_access("0.0.0.0:3000"));
        assert!(ids.get("bob").is_none());
    }

    #[test]
    fn an_empty_file_is_an_empty_index() {
        let file = File::new("empty", &serde_json::json!({}));
        let ids = Identities::load(file.path(), Arc::default(), crate::log::stderr()).unwrap();
        assert!(ids.is_empty());
        assert_eq!(ids.find(&public(ALICE_PRIVATE)), None);
    }

    #[test]
    fn a_missing_or_invalid_file_fails_the_load() {
        let err = Identities::load(
            "/nonexistent/ids.json",
            Arc::default(),
            crate::log::stderr(),
        )
        .unwrap_err();
        assert!(
            err.starts_with("Failed to read identities file: /nonexistent/ids.json, error: "),
            "{err}"
        );
        let file = File::new("invalid", &serde_json::json!({"a:b": {"keys": [ALICE]}}));
        let err = Identities::load(file.path(), Arc::default(), crate::log::stderr()).unwrap_err();
        assert_eq!(
            err,
            "Invalid identities file: identity name \"a:b\" contains ':'"
        );
    }

    #[test]
    fn unanchored_remotes_and_names_shared_with_password_users_are_warned_about() {
        let file = File::new(
            "warn",
            &serde_json::json!({"alice": {"keys": [ALICE], "remotes": ["0.0.0.0:3000", "^ok$", "*"]}}),
        );
        let users = crate::users::Users::default();
        users.upsert(chisel_core::users::User::allow_all("alice", "pw"));
        let (log, lines) = captured();
        Identities::load(file.path(), Arc::new(users), log).unwrap();
        let lines = lines.lock().unwrap();
        assert!(
            lines.contains(
                &"server: identities: pattern \"0.0.0.0:3000\" (identity alice) is unanchored \
                  and may match unintended addresses; anchor it with ^ and $"
                    .to_string()
            ),
            "{lines:?}"
        );
        assert!(
            lines.contains(
                &"server: name \"alice\" is both a password user and a key identity; \
                  they are separate"
                    .to_string()
            ),
            "{lines:?}"
        );
        assert_eq!(lines.len(), 4, "one warning each: {lines:?}");
    }

    #[test]
    fn a_failed_reload_keeps_the_old_index_and_a_good_one_notifies() {
        let file = File::new("reload", &two_identities());
        let ids = Identities::load(file.path(), Arc::default(), crate::log::stderr()).unwrap();
        let mut changed = ids.subscribe();
        file.rewrite("{");
        assert!(ids.reload().is_err());
        assert_eq!(ids.owner(ALICE_FINGERPRINT).as_deref(), Some("alice"));
        assert!(!changed.has_changed().unwrap(), "a failed reload notified");
        file.rewrite(&serde_json::json!({"ci": {"keys": [CI]}}).to_string());
        ids.reload().unwrap();
        assert!(changed.has_changed().unwrap(), "a reload did not notify");
        changed.mark_unchanged();
        assert_eq!(ids.owner(ALICE_FINGERPRINT), None);
        assert!(
            !ids.get("ci").unwrap().has_access("x:1"),
            "remotes now absent"
        );
    }

    /// The file is watched like the authfile: a change is reloaded once it settles. On a paused
    /// clock the debounce ticks pass at once.
    #[tokio::test(start_paused = true)]
    async fn the_watcher_reloads_a_changed_file() {
        let file = File::new("watch", &two_identities());
        let ids =
            Arc::new(Identities::load(file.path(), Arc::default(), crate::log::stderr()).unwrap());
        let watcher = tokio::spawn(ids.clone().watch());
        file.rewrite(&serde_json::json!({"bob": {"keys": [ALICE]}}).to_string());
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        watcher.abort();
        assert_eq!(ids.owner(ALICE_FINGERPRINT).as_deref(), Some("bob"));
    }
}
