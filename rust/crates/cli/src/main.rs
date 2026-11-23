//! The `chisel` binary: `chisel server` and `chisel client`.

use std::process::ExitCode;

use chisel_client::ClientArgs;
use chisel_core::BUILD_VERSION;
use chisel_server::ServerArgs;
use clap::{Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(
    name = "chisel",
    disable_version_flag = true,
    arg_required_else_help = true
)]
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
    let cli = Cli::parse();
    let result = match cli.command {
        _ if cli.version => {
            println!("{BUILD_VERSION}");
            Ok(())
        }
        Some(Command::Server(args)) => chisel_server::run(args),
        Some(Command::Client(args)) => chisel_client::run(args),
        None => Err("a command is required".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("{msg}");
            ExitCode::from(1)
        }
    }
}
