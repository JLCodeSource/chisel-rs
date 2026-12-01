//! The server's user index: `--auth` plus `--authfile` (`server.go:60-77`, `users.go`).

use crate::log::info;
use chisel_core::users::{User, parse_auth, parse_authfile};

/// Who may connect. Empty means authentication is off and everybody may.
#[derive(Debug, Default)]
pub struct Users {
    users: Vec<User>,
}

impl Users {
    /// Build the index from `--auth` and `--authfile`; `Err` is the fatal startup message.
    /// The `--auth` user is pinned: it wins name clashes with the authfile.
    pub fn load(auth: Option<&str>, authfile: Option<&str>) -> Result<Users, String> {
        let mut users = Vec::new();
        if let Some(auth) = auth.filter(|a| !a.is_empty()) {
            let (name, pass) = parse_auth(auth);
            if name.is_empty() {
                return Err("server: invalid auth string, expected <user>:<pass>".into());
            }
            users.push(User::allow_all(&name, &pass));
        }
        if let Some(path) = authfile.filter(|p| !p.is_empty()) {
            info!("users: Loading configuration file {path}");
            let content = std::fs::read_to_string(path)
                .map_err(|e| format!("Failed to read auth file: {path}, error: {e}"))?;
            for user in parse_authfile(&content).map_err(|e| e.to_string())? {
                if !users.iter().any(|u| u.name == user.name) {
                    users.push(user);
                }
            }
        }
        Ok(Users { users })
    }

    /// Re-read the authfile, replacing its users and keeping the pinned `--auth` user.
    pub fn reload(&self) -> Result<(), String> {
        Err("not implemented".into())
    }

    pub fn is_empty(&self) -> bool {
        self.users.is_empty()
    }

    /// The user named `name`, if any.
    pub fn get(&self, name: &str) -> Option<&User> {
        self.users.iter().find(|u| u.name == name)
    }

    /// `Some(user)` if the name exists and the password matches (`server.go:196-214`).
    pub fn authenticate(&self, name: &str, pass: &str) -> Option<&User> {
        self.get(name)
            .filter(|u| constant_time_eq(u.pass.as_bytes(), pass.as_bytes()))
    }
}

/// Go's `subtle.ConstantTimeCompare`: no early exit on the first differing byte.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn authfile(content: &str) -> (tempdir::Guard, String) {
        let dir = tempdir::Guard::new();
        let path = dir.path().join("users.json");
        std::fs::write(&path, content).unwrap();
        let path = path.to_string_lossy().into_owned();
        (dir, path)
    }

    /// A throwaway directory, removed on drop (no extra dev-dependency).
    mod tempdir {
        use std::path::{Path, PathBuf};

        pub struct Guard(PathBuf);

        impl Guard {
            pub fn new() -> Guard {
                static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let dir =
                    std::env::temp_dir().join(format!("chisel-users-{}-{n}", std::process::id()));
                std::fs::create_dir_all(&dir).unwrap();
                Guard(dir)
            }

            pub fn path(&self) -> &Path {
                &self.0
            }
        }

        impl Drop for Guard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    #[test]
    fn no_auth_means_everybody_may_connect() {
        let users = Users::load(None, None).unwrap();
        assert!(users.is_empty());
    }

    #[test]
    fn auth_flag_defines_one_user() {
        let users = Users::load(Some("foo:bar"), None).unwrap();
        assert!(!users.is_empty());
        assert!(users.authenticate("foo", "bar").is_some());
        assert!(users.authenticate("foo", "wrong").is_none());
        assert!(users.authenticate("mallory", "bar").is_none());
        assert!(users.authenticate("", "").is_none());
        assert!(users.get("foo").unwrap().has_access("anything:1"));
    }

    #[test]
    fn auth_string_without_a_colon_is_fatal() {
        let err = Users::load(Some("../bench/userfile"), None).unwrap_err();
        assert_eq!(err, "server: invalid auth string, expected <user>:<pass>");
    }

    #[test]
    fn authfile_users_carry_their_address_patterns() {
        let (_dir, path) = authfile(r#"{"alice:s3cret": ["^db:5432$"], "bob:pw": [""]}"#);
        let users = Users::load(None, Some(&path)).unwrap();
        assert!(
            users
                .authenticate("alice", "s3cret")
                .unwrap()
                .has_access("db:5432")
        );
        assert!(!users.get("alice").unwrap().has_access("db:5433"));
        assert!(users.get("bob").unwrap().has_access("db:5433"));
    }

    #[test]
    fn missing_authfile_is_fatal_with_gos_message() {
        let err = Users::load(None, Some("/nonexistent/users.json")).unwrap_err();
        assert!(
            err.starts_with("Failed to read auth file: /nonexistent/users.json, error: "),
            "{err}"
        );
    }

    #[test]
    fn bad_authfile_contents_use_the_core_error_text() {
        let (_dir, path) = authfile(r#"{"nopass": []}"#);
        assert_eq!(
            Users::load(None, Some(&path)).unwrap_err(),
            "Invalid user:pass string"
        );
        let (_dir, path) = authfile("[");
        assert!(
            Users::load(None, Some(&path))
                .unwrap_err()
                .starts_with("Invalid JSON: ")
        );
    }

    #[test]
    fn auth_flag_wins_a_name_clash_with_the_authfile() {
        let (_dir, path) = authfile(r#"{"foo:other": ["^only:1$"]}"#);
        let users = Users::load(Some("foo:bar"), Some(&path)).unwrap();
        assert!(users.authenticate("foo", "bar").is_some());
        assert!(users.authenticate("foo", "other").is_none());
        assert!(users.get("foo").unwrap().has_access("anything:2"));
    }

    #[test]
    fn reload_picks_up_added_removed_and_changed_users() {
        let (dir, path) = authfile(r#"{"alice:old": [""], "bob:pw": [""]}"#);
        let users = Users::load(None, Some(&path)).unwrap();
        std::fs::write(
            dir.path().join("users.json"),
            r#"{"alice:new": ["^x:1$"], "carol:pw": [""]}"#,
        )
        .unwrap();
        users.reload().unwrap();
        assert!(users.authenticate("alice", "new").is_some());
        assert!(users.authenticate("alice", "old").is_none());
        assert!(users.get("bob").is_none());
        assert!(users.get("carol").is_some());
        assert!(!users.get("alice").unwrap().has_access("y:2"));
    }

    #[test]
    fn reload_keeps_the_pinned_auth_user() {
        let (dir, path) = authfile(r#"{"alice:pw": [""]}"#);
        let users = Users::load(Some("pinned:pw"), Some(&path)).unwrap();
        std::fs::write(dir.path().join("users.json"), r#"{"bob:pw": [""]}"#).unwrap();
        users.reload().unwrap();
        assert!(users.get("pinned").is_some());
        assert!(users.get("alice").is_none());
        assert!(users.get("bob").is_some());
    }

    #[test]
    fn failed_reload_keeps_the_old_users() {
        let (dir, path) = authfile(r#"{"alice:pw": [""]}"#);
        let users = Users::load(None, Some(&path)).unwrap();
        std::fs::write(dir.path().join("users.json"), r#"{"trunc"#).unwrap();
        assert!(users.reload().unwrap_err().starts_with("Invalid JSON: "));
        assert!(users.get("alice").is_some());
    }
}
