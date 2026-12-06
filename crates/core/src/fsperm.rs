//! Permission checks for the files that hold secrets or decide who may connect (threats
//! T-ID-4, T-MAP-5): keys, the identities file, the authfile and chain files. Unix only;
//! elsewhere every check passes, as there are no mode bits to read.

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    /// A file called `name` with `mode`, in a directory of its own.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str, mode: u32) -> Temp {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static N: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "chisel-fsperm-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(name);
            std::fs::write(&path, "secret").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            Temp(path)
        }

        fn path(&self) -> &str {
            self.0.to_str().unwrap()
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    /// A key is private to its owner, as for ssh: any group or other access warns.
    #[test]
    fn a_key_file_open_to_group_or_others_is_warned_about() {
        for mode in [0o600, 0o400, 0o700] {
            let f = Temp::new("key", mode);
            assert_eq!(key_file_warning(f.path()), None, "{mode:o}");
        }
        for mode in [0o640, 0o604, 0o644, 0o660, 0o666, 0o610] {
            let f = Temp::new("key", mode);
            let path = f.path();
            assert_eq!(
                key_file_warning(path),
                Some(format!(
                    "key file {path} is accessible by group or others (mode {mode:o}); anyone \
                     who can read it can impersonate this server: chmod 600 {path}"
                )),
                "{mode:o}"
            );
        }
        assert_eq!(key_file_warning("/nonexistent/chisel-key"), None);
    }

    /// Files that can hold passwords or policy: group or others reading them warns (B-187).
    #[test]
    fn a_secret_file_readable_by_others_is_warned_about() {
        for mode in [0o600, 0o640 & !0o040, 0o620, 0o602] {
            let f = Temp::new("chain.json", mode);
            assert_eq!(
                secret_file_warning(f.path(), "chain file", "it can hold passwords"),
                None,
                "{mode:o}"
            );
        }
        for mode in [0o640, 0o604, 0o644, 0o664] {
            let f = Temp::new("chain.json", mode);
            let path = f.path();
            assert_eq!(
                secret_file_warning(path, "chain file", "it can hold passwords"),
                Some(format!(
                    "chain file {path} is readable by group or others (mode {mode:o}); it can hold passwords"
                )),
                "{mode:o}"
            );
        }
    }

    /// Anyone able to write the identities file or authfile decides who may connect.
    #[test]
    fn a_policy_file_writable_by_everyone_is_warned_about() {
        for mode in [0o600, 0o644, 0o664, 0o640] {
            let f = Temp::new("identities.json", mode);
            assert_eq!(
                world_writable_warning(f.path(), "identities file"),
                None,
                "{mode:o}"
            );
        }
        for mode in [0o666, 0o602, 0o622, 0o646] {
            let f = Temp::new("identities.json", mode);
            let path = f.path();
            assert_eq!(
                world_writable_warning(path, "identities file"),
                Some(format!(
                    "identities file {path} is writable by everyone (mode {mode:o}); anyone could \
                     change who may connect: chmod o-w {path}"
                )),
                "{mode:o}"
            );
        }
    }

    /// The client's `--identity` key is ours, not Go's: loose permissions are an error.
    #[test]
    fn a_client_key_open_to_group_or_others_is_refused() {
        let ok = Temp::new("id_ed25519", 0o600);
        assert_eq!(require_private_key(ok.path()), Ok(()));
        let loose = Temp::new("id_ed25519", 0o644);
        let path = loose.path();
        assert_eq!(
            require_private_key(path),
            Err(format!(
                "client key {path} is accessible by group or others (mode 644); restrict it: chmod 600 {path}"
            ))
        );
        assert_eq!(
            require_private_key("/nonexistent/key"),
            Ok(()),
            "the read reports a missing file"
        );
    }

    /// Files the code creates are private from the first byte, with no window between
    /// creating and restricting them.
    #[test]
    fn private_files_are_created_with_mode_0600() {
        let dir = std::env::temp_dir().join(format!("chisel-fsperm-create-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("file");
        let _ = std::fs::remove_file(&path);
        {
            use std::io::Write;
            let mut file = private_options()
                .write(true)
                .create_new(true)
                .open(&path)
                .unwrap();
            file.write_all(b"x").unwrap();
        }
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
