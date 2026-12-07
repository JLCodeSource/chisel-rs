//! Decision 0011 §8 on Windows: the control endpoint is a named pipe, `\\.\pipe\<name>`,
//! reachable by the current user alone. The parts that are plain string logic live here, so
//! they are tested on every platform; the pipe itself is in `windows.rs`.

const PREFIX: &str = r"\\.\pipe\";

/// The pipe path for `--control <name>`: a bare name, or `\\.\pipe\<name>` itself. Anything
/// that names another machine's pipe or another namespace is refused.
pub fn pipe_path(name: &str) -> Result<String, String> {
    let local = name
        .get(..PREFIX.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(PREFIX));
    let bare = if local { &name[PREFIX.len()..] } else { name };
    let fine =
        !bare.is_empty() && !bare.contains(['\\', '/', ':']) && !bare.contains(char::is_control);
    match fine {
        true if local => Ok(name.to_string()),
        true => Ok(format!("{PREFIX}{bare}")),
        false => Err(format!(
            r"a control pipe is a plain name or \\.\pipe\<name>, not {name:?}"
        )),
    }
}

/// The SDDL for a pipe only `sid` may use: a protected DACL (no inherited entries) with one
/// allow-all entry for that SID. `sid` is checked, since it ends up inside the descriptor text.
pub fn owner_only_sddl(sid: &str) -> Result<String, String> {
    let digits = sid.strip_prefix("S-1-").map(|rest| {
        rest.split('-')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    });
    match digits {
        Some(true) => Ok(format!("D:P(A;;GA;;;{sid})")),
        _ => Err(format!("not a security identifier: {sid:?}")),
    }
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
