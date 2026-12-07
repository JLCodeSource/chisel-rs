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
