//! chisel client mode. Flag names match `chisel client --help` of the Go original.
//!
//! This crate is an internal building block of the [chisel-rs](https://crates.io/crates/chisel-rs)
//! binary, published only so that `cargo install chisel-rs` works. It has no stable API yet:
//! any release may change it.

use chisel_core::duration::{env_duration, parse_duration};
use chisel_core::remote::{Remote, decode_remote};
use chisel_core::users::parse_auth;
use clap::Args;
use retry::Retry;
use server_url::parse_server_url;
use std::time::Duration;

pub mod config;
mod connect;
mod headers;
mod log;
mod proxy;
mod retry;
mod reverse;
pub mod server_url;
mod tls;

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

/// An option that is set and non-empty (Go treats an empty flag value as unset).
fn non_empty(v: Option<&str>) -> Option<&str> {
    v.filter(|v| !v.is_empty())
}

/// Run the client, reconnecting per `--max-retry-count`.
pub fn run(args: ClientArgs) -> Result<(), String> {
    // Go parses --keepalive as a duration while parsing flags, so a bad value fails first.
    let keepalive = parse_duration(&args.keepalive)
        .map_err(|e| format!("invalid value for flag --keepalive: {e}"))?;
    let mut headers = headers::parse_headers(&args.header)?;
    // Go moves --hostname onto the Host header and the TLS name; --sni overrides only the latter.
    if let Some(h) = non_empty(args.hostname.as_deref()) {
        headers::set_header(&mut headers, "Host", h);
    }
    let server_name = non_empty(args.sni.as_deref()).or(non_empty(args.hostname.as_deref()));
    let remotes = validate_remotes(&args.remotes)?;
    let server = parse_server_url(&args.server)?;
    let proxy = non_empty(args.proxy.as_deref())
        .map(proxy::Proxy::parse)
        .transpose()?;
    validate_auth(args.auth.as_deref())?;
    chisel_core::log::set_verbose(args.verbose);
    let tls = server
        .tls
        .then(|| {
            tls::client_config(tls::TlsOptions {
                skip_verify: args.tls_skip_verify,
                ca: args.tls_ca.as_deref(),
                cert: args.tls_cert.as_deref(),
                key: args.tls_key.as_deref(),
            })
        })
        .transpose()?;
    let retry = Retry::from_flags(
        args.max_retry_count,
        &args.min_retry_interval,
        &args.max_retry_interval,
    )?;
    // Go writes it after building the client, before connecting (main.go:356).
    if args.pid {
        chisel_core::pid::write_pid_file()?;
    }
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
                    tls: tls.as_ref(),
                    headers: &headers,
                    server_name,
                    proxy: proxy.as_ref(),
                    ssh_wait: env_duration(
                        &|k| std::env::var(k).ok(),
                        "SSH_WAIT",
                        Duration::from_secs(35),
                    ),
                    keepalive,
                    ping_timeout: std::env::var("CHISEL_PING_TIMEOUT")
                        .ok()
                        .and_then(|v| parse_duration(&v).ok()),
                    ws_buff_size: std::env::var("CHISEL_WS_BUFF_SIZE")
                        .ok()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0),
                    ws_timeout: Some(env_duration(
                        &|k| std::env::var(k).ok(),
                        "WS_TIMEOUT",
                        Duration::from_secs(45),
                    )),
                },
                retry,
                chisel_core::signal::install(),
            )
            .await
        })
}

/// Whether `remote`'s local TCP address can be bound right now (Go `Remote.CanListen`).
fn can_listen(remote: &Remote) -> bool {
    std::net::TcpListener::bind(remote.local()).is_ok()
}

/// Go `NewClient`'s remote validation (client/client.go:154-174), in Go's order.
fn validate_remotes(specs: &[String]) -> Result<Vec<Remote>, String> {
    let remotes = specs
        .iter()
        .map(|s| decode_remote(s).map_err(|e| format!("Failed to decode remote '{s}': {e}")))
        .collect::<Result<Vec<_>, _>>()?;
    if remotes.iter().filter(|r| r.stdio).count() > 1 {
        return Err("Only one stdio is allowed".into());
    }
    // Confirm every non-reverse TCP listener can bind before connecting.
    if let Some(r) = remotes
        .iter()
        .find(|r| !r.reverse && !r.stdio && r.local_proto == "tcp" && !can_listen(r))
    {
        return Err(format!("Client cannot listen on {r}"));
    }
    Ok(remotes)
}

/// Go: an `--auth` that parses to an empty user is fatal (client/client.go:185-187).
fn validate_auth(auth: Option<&str>) -> Result<(), String> {
    match non_empty(auth) {
        Some(a) if parse_auth(a).0.is_empty() => {
            Err("invalid auth string, expected <user>:<pass>".into())
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `udpsocks` is a real remote now (B-096/B-106), no longer "not implemented yet".
    #[test]
    fn udpsocks_remotes_are_accepted() {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let spec = format!("127.0.0.1:{port}:udpsocks");
        let remotes = validate_remotes(&[spec]).expect("udpsocks must validate");
        assert!(remotes[0].udpsocks);
    }
}
