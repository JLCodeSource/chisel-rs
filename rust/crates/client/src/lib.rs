//! chisel client mode. Flag names match `chisel client --help` of the Go original.

use clap::Args;

pub mod config;
pub mod server_url;

/// Run chisel in client mode.
#[derive(Args, Debug, Clone)]
#[command(override_usage = "chisel client [options] <server> <remote> [remote] ...")]
pub struct ClientArgs {
    /// URL of the chisel server.
    #[arg(value_name = "server")]
    pub server: String,
    /// Remotes tunneled through the server, e.g. 3000, 3000:google.com:80, R:2222:localhost:22.
    #[arg(value_name = "remote", required = true)]
    pub remotes: Vec<String>,
    /// Fingerprint of the server's public key for host-key validation.
    #[arg(long)]
    pub fingerprint: Option<String>,
    /// "<user>:<pass>" credentials ($AUTH).
    #[arg(long, env = "AUTH")]
    pub auth: Option<String>,
    /// Keepalive interval with a unit, e.g. '5s' or '2m' (default 25s; 0s disables).
    #[arg(long, default_value = "25s")]
    pub keepalive: String,
    /// Maximum number of retries before exiting (default unlimited).
    #[arg(long, default_value_t = -1, allow_negative_numbers = true)]
    pub max_retry_count: i64,
    /// Minimum wait before retrying after a disconnection (default 1s).
    #[arg(long, default_value = "1s")]
    pub min_retry_interval: String,
    /// Maximum wait before retrying after a disconnection (default 5m).
    #[arg(long, default_value = "5m")]
    pub max_retry_interval: String,
    /// HTTP CONNECT or SOCKS5 proxy used to reach the server.
    #[arg(long)]
    pub proxy: Option<String>,
    /// Skip server TLS certificate verification.
    #[arg(long)]
    pub tls_skip_verify: bool,
    /// Root certificate bundle used to verify the server.
    #[arg(long)]
    pub tls_ca: Option<String>,
    /// PEM client certificate (mutual TLS).
    #[arg(long)]
    pub tls_cert: Option<String>,
    /// PEM client private key (mutual TLS).
    #[arg(long)]
    pub tls_key: Option<String>,
    /// Enable verbose logging.
    #[arg(long, short)]
    pub verbose: bool,
    /// Custom header "Name: Value" (repeatable).
    #[arg(long)]
    pub header: Vec<String>,
    /// Set the 'Host' header (defaults to the host in the server URL).
    #[arg(long)]
    pub hostname: Option<String>,
    /// Override the TLS server name (defaults to the hostname).
    #[arg(long)]
    pub sni: Option<String>,
    /// Generate pid file in the current working directory.
    #[arg(long)]
    pub pid: bool,
}

/// Run the client. Not implemented yet: the CLI shell only parses flags.
pub fn run(_args: ClientArgs) -> Result<(), String> {
    Err("chisel client: not implemented yet".into())
}
