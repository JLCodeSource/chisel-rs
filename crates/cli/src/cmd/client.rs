//! `chisel client`: the flags, `--header`/`--hostname`/`--sni` and process concerns (pid
//! file, signals) around the [`Client`] handle. Flag names match the Go original's.

use std::time::Duration;

use chisel_core::duration::parse_duration;
use chisel_rs::client::{Client, Config};
use clap::Args;

use super::{block_on, chain, headers, wait_or_interrupt};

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
    /// `<user>:<pass>` credentials (`$AUTH`).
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
    /// chisel-rs extension mode: negotiate extensions beyond Go chisel with the peer.
    #[arg(long)]
    pub extended: bool,
    /// The domain of extensions' wire names (decision 0005 §4); needs `--extended`.
    #[arg(long)]
    pub extension_domain: Option<String>,
    /// One-command chain (decision 0012): jump hops `url1,url2`, or `@file`; needs `--extended`.
    #[arg(long)]
    pub chain: Option<String>,
    /// The client key for public-key authentication: a path, or the key itself
    /// (`$CHISEL_IDENTITY`). Needs `--extended` (decision 0006 §3).
    #[arg(long, env = "CHISEL_IDENTITY")]
    pub identity: Option<String>,
}

impl ClientArgs {
    /// The extension flags given, as `--name` (decision 0005 §1): each is valid only with
    /// `--extended`. Each extension adds its own.
    pub fn extension_flags(&self) -> Vec<&'static str> {
        let mut used = Vec::new();
        if self.extension_domain.is_some() {
            used.push("--extension-domain");
        }
        if self.chain.is_some() {
            used.push("--chain");
        }
        if self.identity.is_some() {
            used.push("--identity");
        }
        used
    }
}

/// Run the client, reconnecting per `--max-retry-count`, until SIGINT/SIGTERM.
pub fn run(args: ClientArgs) -> Result<(), String> {
    // Go parses the durations while parsing flags, so a bad value fails first.
    let keepalive = parse_duration(&args.keepalive)
        .map_err(|e| format!("invalid value for flag --keepalive: {e}"))?;
    let min_retry_interval = parse_interval(&args.min_retry_interval)?;
    let max_retry_interval = parse_interval(&args.max_retry_interval)?;
    let mut headers = headers::parse_headers(&args.header)?;
    let server_name =
        headers::apply_hostname(&mut headers, args.hostname.as_deref(), args.sni.as_deref());
    let mut config = Config::default();
    config.server = args.server;
    config.remotes = args.remotes;
    config.fingerprint = args.fingerprint.unwrap_or_default();
    config.auth = args.auth.unwrap_or_default();
    config.keepalive = keepalive;
    // A negative count (the default -1) retries forever.
    config.max_retry_count = u32::try_from(args.max_retry_count).ok();
    config.min_retry_interval = min_retry_interval;
    config.max_retry_interval = max_retry_interval;
    config.proxy = args.proxy.unwrap_or_default();
    config.headers = headers;
    config.tls.skip_verify = args.tls_skip_verify;
    config.tls.ca = args.tls_ca.unwrap_or_default();
    config.tls.cert = args.tls_cert.unwrap_or_default();
    config.tls.key = args.tls_key.unwrap_or_default();
    config.tls.server_name = server_name;
    config.verbose = args.verbose;
    config.extended = args.extended;
    config.extension_domain = args.extension_domain.clone().unwrap_or_default();
    if let Some(spec) = &args.chain {
        let inherited = chain::Inherited {
            tls_ca: &config.tls.ca,
            tls_skip_verify: config.tls.skip_verify,
        };
        config.chain = chain::hops(spec, inherited, &|name| std::env::var(name).ok())?;
    }
    config.identity = args.identity.unwrap_or_default();
    let client = Client::new(config).map_err(|e| e.to_string())?;
    // Go writes it after building the client, before connecting (main.go:356).
    if args.pid {
        chisel_core::pid::write_pid_file()?;
    }
    block_on(async {
        let interrupt = chisel_core::signal::install();
        client.start().await?;
        wait_or_interrupt(interrupt, || client.wait(), || client.close()).await
    })
}

/// A `--min-retry-interval` / `--max-retry-interval` value; the error is Go's flag-parse text.
fn parse_interval(value: &str) -> Result<Duration, String> {
    parse_duration(value).map_err(|e| format!("chisel client: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_intervals_parse_like_go_flags() {
        assert_eq!(parse_interval("2s"), Ok(Duration::from_secs(2)));
        assert_eq!(parse_interval("0s"), Ok(Duration::ZERO));
        assert!(
            parse_interval("soon")
                .unwrap_err()
                .starts_with("chisel client: ")
        );
    }
}
