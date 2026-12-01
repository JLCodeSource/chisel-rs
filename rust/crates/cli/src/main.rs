//! The `chisel` binary: `chisel server` and `chisel client`.

mod help;

use std::process::ExitCode;

use chisel_client::ClientArgs;
use chisel_core::BUILD_VERSION;
use chisel_server::ServerArgs;
use clap::{Parser, Subcommand};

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
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(text) = help::for_args(&args, BUILD_VERSION) {
        print!("{text}");
        return ExitCode::SUCCESS;
    }
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) if !e.use_stderr() => e.exit(),
        Err(e) => {
            eprint!(
                "{}",
                help::usage_error(&args, BUILD_VERSION, usage_message(&e).as_deref())
            );
            return ExitCode::from(1);
        }
    };
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            // Go: `log.Fatal(err)`.
            chisel_core::log::print_stamped(&msg);
            ExitCode::from(1)
        }
    }
}

/// Go's `Error:` text for a clap parse error; `None` where Go prints help alone
/// (missing positionals).
fn usage_message(e: &clap::Error) -> Option<String> {
    use clap::error::{ContextKind, ErrorKind};
    let ctx = |k| e.get(k).map(ToString::to_string);
    match e.kind() {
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
    }
}

fn run(cli: Cli) -> Result<(), String> {
    if cli.version {
        println!("{BUILD_VERSION}");
        return Ok(());
    }
    match cli.command {
        Some(Command::Server(args)) => chisel_server::run(args),
        Some(Command::Client(args)) => chisel_client::run(args),
        None => Err("a command is required".into()),
    }
}
