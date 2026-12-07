//! Go-compatible help screens. The text is embedded verbatim from the Go
//! binary's output (see `src/help/*.txt`), with the build version substituted,
//! so help is byte-identical to jpillora/opts as configured in Go's `main.go`.
//! `server` and `client` help then add the `chisel-rs extensions:` block (decision 0005 §1),
//! after all of Go's text, so Go's help stays a byte-identical prefix.

const ROOT: &str = include_str!("help/root.txt");
const SERVER: &str = include_str!("help/server.txt");
const CLIENT: &str = include_str!("help/client.txt");
const EXTENSIONS: &str = include_str!("help/extensions.txt");
const SERVER_EXTENSIONS: &str = include_str!("help/server-extensions.txt");
const CLIENT_EXTENSIONS: &str = include_str!("help/client-extensions.txt");

fn is_help_flag(arg: &str) -> bool {
    matches!(arg, "--help" | "-help" | "--h" | "-h")
}

/// One of the three help screens.
#[derive(Clone, Copy)]
enum Screen {
    Root,
    Server,
    Client,
}

impl Screen {
    /// The screen for the command `args` selects (`server`, `client`, else root).
    fn of(args: &[String]) -> Screen {
        match args.first().map(String::as_str) {
            Some("server") => Screen::Server,
            Some("client") => Screen::Client,
            _ => Screen::Root,
        }
    }

    /// Go's text with the build version substituted; `server` and `client` add the
    /// extensions block after it: the shared lines, then the command's own extension flags,
    /// which close the block with its blank line.
    fn render(self, version: &str) -> String {
        let (go, extensions, own) = match self {
            Screen::Root => (ROOT, "", ""),
            Screen::Server => (SERVER, EXTENSIONS, SERVER_EXTENSIONS),
            Screen::Client => (CLIENT, EXTENSIONS, CLIENT_EXTENSIONS),
        };
        go.replace("{version}", version) + extensions + own
    }
}

/// Go reports an unknown flag as the user typed it: turn `--name` back into
/// `-name` when `original` used the single-dash spelling.
fn as_typed(message: String, original: &[String]) -> String {
    let Some(flag) = message.strip_prefix("unknown flag: --") else {
        return message;
    };
    let single = format!("-{flag}");
    let typed = original
        .iter()
        .any(|a| a.split('=').next() == Some(single.as_str()));
    if typed {
        format!("unknown flag: {single}")
    } else {
        message
    }
}

/// What Go prints on stderr (exit 1) for a usage error: the selected
/// command's help, then an `Error:` block when `message` is given.
pub fn usage_error(args: &[String], version: &str, message: Option<&str>) -> String {
    let mut text = Screen::of(args).render(version);
    if let Some(m) = message {
        text.push_str(&format!("  Error:\n    {m}\n\n"));
    }
    text
}

/// Go's `Error:` text for a clap parse error; `None` where Go prints help alone
/// (missing positionals). `original` is argv as typed (see [`crate::argv::normalize_args`]).
pub fn usage_message(e: &clap::Error, original: &[String]) -> Option<String> {
    use clap::error::{ContextKind, ErrorKind};
    let ctx = |k| e.get(k).map(ToString::to_string);
    let message = match e.kind() {
        ErrorKind::MissingRequiredArgument
        | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => None,
        ErrorKind::UnknownArgument => {
            let arg = ctx(ContextKind::InvalidArg)?;
            Some(if arg.starts_with('-') {
                format!("unknown flag: {arg}")
            } else {
                format!("unexpected arguments: {arg}")
            })
        }
        ErrorKind::InvalidSubcommand => Some(format!(
            "unexpected arguments: {}",
            ctx(ContextKind::InvalidSubcommand)?
        )),
        ErrorKind::InvalidValue if ctx(ContextKind::InvalidValue).as_deref() == Some("") => {
            let arg = ctx(ContextKind::InvalidArg)?;
            let flag = arg.split_whitespace().next().unwrap_or(&arg);
            Some(format!("flag needs an argument: {flag}"))
        }
        _ => {
            let msg = e.to_string();
            let first = msg.lines().next().unwrap_or_default();
            Some(first.trim_start_matches("error: ").to_string())
        }
    };
    message.map(|m| as_typed(m, original))
}

/// Returns the help screen Go would print on stdout (exit 0) for `args`
/// (without `argv[0]`), or `None` if the arguments are not a help request and
/// should be parsed normally. No arguments at all prints root help, like Go.
pub fn for_args(args: &[String], version: &str) -> Option<String> {
    match args.first().map(String::as_str) {
        None => {}
        Some(_) if !args.iter().any(|a| is_help_flag(a)) => return None,
        Some("server" | "client") => {}
        // A leading flag (`--help`, `-v -h`, ...) stays at the root.
        Some(first) if first.starts_with('-') => {}
        // Unknown command: not help; let the parser report it.
        Some(_) => return None,
    }
    Some(Screen::of(args).render(version))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    /// Decision 0007 §3: the VPN addressing flags are on the server's extension screen.
    #[test]
    fn server_extension_help_lists_the_vpn_addressing_flags() {
        for flag in ["--vpn-pool", "--vpn-dns"] {
            assert!(
                SERVER_EXTENSIONS.contains(flag),
                "{flag} is not in the help"
            );
        }
    }

    /// Decision 0007 §4: the help says what ping through the VPN needs on the server.
    #[test]
    fn server_extension_help_says_when_vpn_ping_works() {
        let help = SERVER_EXTENSIONS
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        for phrase in [
            "ICMP sockets",
            "net.ipv4.ping_group_range",
            "not on Windows servers",
        ] {
            assert!(help.contains(phrase), "{phrase:?} is not in the help");
        }
    }

    /// crs-10g.3: the client's VPN flags are in its extension help.
    #[test]
    fn client_extension_help_lists_the_vpn_flags() {
        for flag in ["--vpn-socks", "--vpn-http", "--vpn-route"] {
            assert!(
                CLIENT_EXTENSIONS.contains(flag),
                "{flag} is not in the help"
            );
        }
    }

    #[test]
    fn selects_screen_and_substitutes_version() {
        let root = for_args(&[], "1.2.3").unwrap();
        assert!(root.contains("Usage: chisel [options] <command>") && root.contains("1.2.3"));
        assert!(!root.contains("{version}"));
        let server = for_args(&args(&["server", "-h"]), "x").unwrap();
        assert!(server.contains("Usage: chisel server [options]"));
        let client = for_args(&args(&["client", "--help"]), "x").unwrap();
        assert!(client.contains("Usage: chisel client [options]"));
    }

    #[test]
    fn usage_error_appends_error_block_to_the_selected_screen() {
        let e = usage_error(&args(&["server", "--x"]), "v", Some("unknown flag: --x"));
        assert!(
            e.contains("Usage: chisel server")
                && e.ends_with("  Error:\n    unknown flag: --x\n\n")
        );
        let e = usage_error(&args(&["bogus"]), "v", None);
        assert!(e.contains("Usage: chisel [options] <command>") && !e.contains("Error:"));
    }

    #[test]
    fn non_help_arguments_fall_through_to_the_parser() {
        for a in [
            &["server", "--port", "1"][..],
            &["bogus", "--help"],
            &["--version"],
        ] {
            assert!(for_args(&args(a), "x").is_none(), "{a:?}");
        }
    }
}
