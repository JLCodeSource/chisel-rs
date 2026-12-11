//! The `chisel` binary: `chisel server`, `chisel client` and `chisel mapping`.

#![deny(unsafe_code)]

mod argv;
mod cmd;
mod help;

use std::process::ExitCode;

use chisel_core::BUILD_VERSION;
use clap::{CommandFactory, Parser, Subcommand};
use cmd::client::ClientArgs;
use cmd::server::ServerArgs;

#[derive(Parser, Debug)]
#[command(name = "chisel", disable_version_flag = true)]
struct Cli {
    /// Display version (prints the bare build version, like the Go original).
    #[arg(long, short = 'v')]
    version: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Runs chisel in server mode
    Server(ServerArgs),
    /// Runs chisel in client mode
    Client(ClientArgs),
    /// Changes a running client's dynamic mappings through its `--control` socket or pipe
    #[cfg(any(unix, windows))]
    Mapping(cmd::control::MappingArgs),
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(text) = help::for_args(&args, BUILD_VERSION) {
        print!("{text}");
        return ExitCode::SUCCESS;
    }
    if let Some(message) = help::unknown_topic(&args) {
        eprint!("{}", help::usage_error(&[], BUILD_VERSION, Some(&message)));
        return ExitCode::from(1);
    }
    let cli = match parse(&args) {
        Ok(cli) => cli,
        Err(e) if !e.use_stderr() => e.exit(),
        Err(e) => {
            eprint!(
                "{}",
                help::usage_error(
                    &args,
                    BUILD_VERSION,
                    help::usage_message(&e, &args).as_deref()
                )
            );
            return ExitCode::from(1);
        }
    };
    if let Err(m) = cli
        .command
        .as_ref()
        .map_or(Ok(()), Command::check_extension_flags)
    {
        eprint!("{}", help::usage_error(&args, BUILD_VERSION, Some(&m)));
        return ExitCode::from(1);
    }
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            // Go: `log.Fatal(err)`.
            chisel_core::log::print_stamped(&msg);
            ExitCode::from(1)
        }
    }
}

impl Command {
    /// An extension flag without `--extended` is a usage error (decision 0005 §1).
    fn check_extension_flags(&self) -> Result<(), String> {
        match self {
            Command::Server(a) => cmd::require_extended(a.extended, &a.extension_flags())
                .and_then(|()| a.vpn_flags_need_vpn())
                .and_then(|()| a.offer_flags_need_offer())
                .and_then(|()| a.flags_need_domain()),
            Command::Client(a) => cmd::require_extended(a.extended, &a.extension_flags())
                .and_then(|()| a.vpn_flags_need_vpn_socks()),
            #[cfg(any(unix, windows))]
            Command::Mapping(_) => Ok(()),
        }
    }
}

/// Parse `args` (without `argv[0]`) after Go-style flag normalization.
fn parse(args: &[String]) -> Result<Cli, clap::Error> {
    let argv =
        std::iter::once("chisel".to_string()).chain(argv::normalize_args(args, &Cli::command()));
    Cli::try_parse_from(argv)
}

fn run(cli: Cli) -> Result<(), String> {
    if cli.version {
        println!("{BUILD_VERSION}");
        return Ok(());
    }
    match cli.command {
        Some(Command::Server(args)) => cmd::server::run(args),
        Some(Command::Client(args)) => cmd::client::run(args),
        #[cfg(any(unix, windows))]
        Some(Command::Mapping(args)) => cmd::control::run(args),
        None => Err("a command is required".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `chisel <args>` prints when `args` asks for help.
    fn help_text(args: &[&str]) -> Option<String> {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        help::for_args(&args, "v")
    }

    /// The command lines of every topic screen, `\\` continuations joined.
    fn examples() -> Vec<String> {
        let topics = help_text(&["help", "topics"]).expect("`chisel help topics` lists the topics");
        let mut found = Vec::new();
        for topic in topics.split_whitespace() {
            let text = help_text(&["help", topic]).expect("every listed topic has a screen");
            let joined = text.replace(" \\\n", " ");
            found.extend(
                joined
                    .lines()
                    .filter_map(|l| l.strip_prefix("    chisel "))
                    .map(str::to_string),
            );
        }
        found
    }

    /// crs-7s0m: an example that does not work is worse than none.
    #[test]
    fn every_help_example_is_a_valid_command_line() {
        for line in examples() {
            let args: Vec<String> = line.split_whitespace().map(str::to_string).collect();
            let cli = parse(&args).unwrap_or_else(|e| panic!("chisel {line}: {e}"));
            let command = cli.command.expect("a subcommand");
            assert_eq!(command.check_extension_flags(), Ok(()), "chisel {line}");
        }
    }

    /// crs-7s0m: every flag Go does not have appears in some topic's example.
    #[test]
    fn every_extension_flag_has_an_example() {
        let words: Vec<String> = examples()
            .iter()
            .flat_map(|l| l.split_whitespace().map(str::to_string))
            .collect();
        let root = Cli::command();
        for name in ["server", "client", "mapping"] {
            let Some(sub) = root.find_subcommand(name) else {
                continue;
            };
            let go = help_text(&[name, "--help"]).unwrap_or_default();
            let go = go.split("chisel-rs extensions:").next().unwrap_or_default();
            for flag in sub.get_arguments().filter_map(|a| a.get_long()) {
                let flag = format!("--{flag}");
                if name != "mapping" && go.contains(&flag) {
                    continue;
                }
                assert!(
                    flag == "--help" || words.contains(&flag),
                    "{name} {flag} has no example in any help topic"
                );
            }
        }
    }

    /// crs-7s0m: a command's `--help` lists every flag it takes.
    #[test]
    fn every_flag_is_in_its_commands_help() {
        let root = Cli::command();
        for name in ["server", "client"] {
            let sub = root.find_subcommand(name).expect("subcommand");
            let help = help_text(&[name, "--help"]).expect("help");
            let listed: Vec<&str> = help
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .collect();
            for flag in sub.get_arguments().filter_map(|a| a.get_long()) {
                let flag = format!("--{flag}");
                assert!(
                    listed.contains(&flag.as_str()),
                    "{name} --help does not list {flag}"
                );
            }
        }
    }
}
