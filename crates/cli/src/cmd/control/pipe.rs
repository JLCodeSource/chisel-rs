//! Decision 0011 §8 on Windows: the control endpoint is a named pipe, `\\.\pipe\<name>`,
//! reachable by the current user alone. The parts that are plain string logic live here, so
//! they are tested on every platform; the pipe itself is in `windows.rs`.

/// The pipe path for `--control <name>`: a bare name, or `\\.\pipe\<name>` itself. Anything
/// that names another machine's pipe or another namespace is refused.
pub fn pipe_path(name: &str) -> Result<String, String> {
    let _ = name;
    todo!("crs-wpe8")
}

/// The SDDL for a pipe only `sid` may use: a protected DACL (no inherited entries) with one
/// allow-all entry for that SID. `sid` is checked, since it ends up inside the descriptor text.
pub fn owner_only_sddl(sid: &str) -> Result<String, String> {
    let _ = sid;
    todo!("crs-wpe8")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_name_is_put_in_the_pipe_namespace() {
        assert_eq!(pipe_path("chisel").unwrap(), r"\\.\pipe\chisel");
        assert_eq!(pipe_path("my-client.1").unwrap(), r"\\.\pipe\my-client.1");
    }

    #[test]
    fn a_full_local_pipe_path_is_kept() {
        assert_eq!(pipe_path(r"\\.\pipe\chisel").unwrap(), r"\\.\pipe\chisel");
        assert_eq!(pipe_path(r"\\.\PIPE\chisel").unwrap(), r"\\.\PIPE\chisel");
    }

    #[test]
    fn another_machine_or_namespace_is_refused() {
        for bad in [
            r"\\server\pipe\chisel",
            r"\\.\mailslot\chisel",
            r"\\?\pipe\chisel",
            r"C:\temp\chisel",
            r"sub\chisel",
            "a/b",
            "",
            r"\\.\pipe\",
            r"\\.\pipe\a\b",
        ] {
            assert!(pipe_path(bad).is_err(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn the_descriptor_allows_one_sid_and_inherits_nothing() {
        assert_eq!(
            owner_only_sddl("S-1-5-21-3623811015-3361044348-30300820-1013").unwrap(),
            "D:P(A;;GA;;;S-1-5-21-3623811015-3361044348-30300820-1013)"
        );
        assert_eq!(
            owner_only_sddl("S-1-5-18").unwrap(),
            "D:P(A;;GA;;;S-1-5-18)"
        );
    }

    #[test]
    fn a_sid_that_could_add_an_entry_is_refused() {
        for bad in [
            "",
            "WD",
            "S-1-5-18)(A;;GA;;;WD",
            "S-1-5-18 ",
            "s-1-5-18",
            "S-1-",
            "S-x-5",
        ] {
            assert!(owner_only_sddl(bad).is_err(), "{bad:?} was accepted");
        }
    }
}
