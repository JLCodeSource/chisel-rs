//! Go-compatible help screens. The text is embedded verbatim from the Go
//! binary's output (see `src/help/*.txt`), with the build version substituted,
//! so help is byte-identical to jpillora/opts as configured in Go's `main.go`.

const ROOT: &str = include_str!("help/root.txt");
const SERVER: &str = include_str!("help/server.txt");
const CLIENT: &str = include_str!("help/client.txt");

fn is_help_flag(arg: &str) -> bool {
    matches!(arg, "--help" | "-help" | "--h" | "-h")
}

fn render(template: &str, version: &str) -> String {
    template.replace("{version}", version)
}

/// The help screen for the command `args` selects (`server`, `client`, else root).
fn screen(args: &[String]) -> &'static str {
    match args.first().map(String::as_str) {
        Some("server") => SERVER,
        Some("client") => CLIENT,
        _ => ROOT,
    }
}

/// Go's flag package (B-011) accepts `-name` as well as `--name`: rewrite every
/// single-dash long flag (`-port`, `-keepalive=5s`) to the double-dash form clap
/// expects. One-letter flags (`-p`, `-v`, `-h`) and everything after `--` stay.
///
/// A flag that takes a value takes the next argument as that value whatever it
/// looks like (B-012, jpillora/opts `parseFlags`), so that argument is never
/// rewritten, and one starting with a dash (`-10`) is joined as `--name=-10` so
/// clap cannot read it as a flag. `cmd` is the clap command being parsed; the
/// first non-flag argument selects its subcommand.
pub fn normalize_args(args: &[String], cmd: &clap::Command) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut current = cmd;
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        if a == "--" {
            out.push(a.clone());
            out.extend(rest.by_ref().cloned());
            break;
        }
        let long = a.starts_with('-') && !a.starts_with("--") && a.len() > 2;
        let arg = if long { format!("-{a}") } else { a.clone() };
        if !arg.starts_with('-') {
            if let Some(sub) = current.find_subcommand(&arg) {
                current = sub;
            }
            out.push(arg);
            continue;
        }
        if arg.contains('=') || !takes_value(current, &arg) {
            out.push(arg);
            continue;
        }
        match rest.next() {
            Some(value) if value.starts_with('-') => out.push(format!("{arg}={value}")),
            Some(value) => out.extend([arg, value.clone()]),
            None => out.push(arg),
        }
    }
    out
}

/// Whether `flag` (`--name` or `-n`) names an argument of `cmd` that takes a value.
fn takes_value(cmd: &clap::Command, flag: &str) -> bool {
    let found = match flag.strip_prefix("--") {
        Some(long) => cmd.get_arguments().find(|a| a.get_long() == Some(long)),
        None => {
            let mut chars = flag[1..].chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => cmd.get_arguments().find(|a| a.get_short() == Some(c)),
                _ => None,
            }
        }
    };
    found.is_some_and(|a| a.get_action().takes_values())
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
    let mut text = render(screen(args), version);
    if let Some(m) = message {
        text.push_str(&format!("  Error:\n    {m}\n\n"));
    }
    text
}

/// Go's `Error:` text for a clap parse error; `None` where Go prints help alone
/// (missing positionals). `original` is argv as typed (see [`normalize_args`]).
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
/// (without argv[0]), or `None` if the arguments are not a help request and
/// should be parsed normally. No arguments at all prints root help, like Go.
pub fn for_args(args: &[String], version: &str) -> Option<String> {
    let template = match args.first().map(String::as_str) {
        None => ROOT,
        Some(_) if !args.iter().any(|a| is_help_flag(a)) => return None,
        Some("server") => SERVER,
        Some("client") => CLIENT,
        // A leading flag (`--help`, `-v -h`, ...) stays at the root.
        Some(first) if first.starts_with('-') => ROOT,
        // Unknown command: not help; let the parser report it.
        Some(_) => return None,
    };
    Some(render(template, version))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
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
    fn normalizes_single_dash_long_flags_only() {
        let n = normalize_args(
            &args(&[
                "server",
                "-port",
                "1",
                "-keepalive=5s",
                "-p",
                "2",
                "-",
                "--x",
                "--",
                "-y",
            ]),
            &<crate::Cli as clap::CommandFactory>::command(),
        );
        assert_eq!(
            n,
            args(&[
                "server",
                "--port",
                "1",
                "--keepalive=5s",
                "-p",
                "2",
                "-",
                "--x",
                "--",
                "-y"
            ])
        );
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
