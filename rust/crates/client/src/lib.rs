//! chisel client mode. Flag names match `chisel client --help` of the Go original.

use chisel_core::remote::decode_remote;
use std::time::Duration;

use clap::Args;
use retry::{format_duration, parse_duration};
use server_url::parse_server_url;

pub mod config;
mod connect;
mod log;
mod retry;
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

/// Run the client, reconnecting per `--max-retry-count`. Signals and proxies come later.
pub fn run(args: ClientArgs) -> Result<(), String> {
    let remotes = args
        .remotes
        .iter()
        .map(|r| decode_remote(r).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(r) = remotes
        .iter()
        .find(|r| r.reverse || r.stdio || r.socks || r.udpsocks || r.remote_proto != "tcp")
    {
        return Err(format!("chisel client: not implemented yet: remote {r}"));
    }
    let server = parse_server_url(&args.server)?;
    if server.tls {
        return Err("chisel client: not implemented yet: wss://".into());
    }
    chisel_core::log::set_verbose(args.verbose);
    let retry = retry_policy(&args)?;
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(async {
            connect::run(
                server,
                remotes,
                connect::Options {
                    auth: args.auth.as_deref(),
                    fingerprint: args.fingerprint.as_deref().unwrap_or_default(),
                },
                retry,
                chisel_core::signal::interrupt(),
            )
            .await
        })
}

/// Go's defaults and clamping for the retry intervals (client/client.go NewClient).
fn retry_policy(args: &ClientArgs) -> Result<connect::Retry, String> {
    let or = |s: &str, default: Duration| -> Result<Duration, String> {
        let d = parse_duration(s).map_err(|e| format!("chisel client: {e}"))?;
        Ok(if d.is_zero() { default } else { d })
    };
    let min_interval = or(&args.min_retry_interval, Duration::from_secs(1))?;
    let mut max_interval = or(&args.max_retry_interval, Duration::from_secs(300))?;
    if max_interval < min_interval {
        eprintln!(
            "client: max-retry-interval ({}) raised to min-retry-interval ({})",
            format_duration(max_interval),
            format_duration(min_interval)
        );
        max_interval = min_interval;
    }
    Ok(connect::Retry {
        max_count: args.max_retry_count,
        min_interval,
        max_interval,
    })
}
