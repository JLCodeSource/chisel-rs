//! chisel server mode. Flag names match `chisel server --help` of the Go original.
//!
//! This crate is an internal building block of the [chisel-rs](https://crates.io/crates/chisel-rs)
//! binary, published only so that `cargo install chisel-rs` works. It has no stable API yet:
//! any release may change it.

use clap::Args;

use crate::log::info;

/// Run chisel in server mode.
#[derive(Args, Debug, Clone, Default)]
#[command(override_usage = "chisel server [options]")]
pub struct ServerArgs {
    /// HTTP listening host (defaults to $HOST, else 0.0.0.0).
    #[arg(long, env = "HOST")]
    pub host: Option<String>,
    /// HTTP listening port (defaults to $PORT, else 8080).
    #[arg(long, short, env = "PORT")]
    pub port: Option<String>,
    /// Path to write a newly generated PEM-encoded SSH private key ("-" for stdout).
    #[arg(long)]
    pub keygen: Option<String>,
    /// (deprecated, use --keygen and --keyfile) Seed for the ECDSA key pair ($CHISEL_KEY).
    #[arg(long)]
    pub key: Option<String>,
    /// Path to a PEM-encoded SSH private key, or the inline "ck-" key ($CHISEL_KEY_FILE).
    #[arg(long)]
    pub keyfile: Option<String>,
    /// Path to a users.json file of {"<user:pass>": ["<addr-regex>", ...]}.
    #[arg(long)]
    pub authfile: Option<String>,
    /// A single user with full access, "<user:pass>" ($AUTH).
    #[arg(long, env = "AUTH")]
    pub auth: Option<String>,
    /// Another HTTP server to proxy ordinary HTTP requests to.
    #[arg(long)]
    pub backend: Option<String>,
    /// Allow clients to access the internal SOCKS5 proxy.
    #[arg(long)]
    pub socks5: bool,
    /// Allow clients to specify reverse port forwarding remotes.
    #[arg(long)]
    pub reverse: bool,
    /// Keepalive interval with a unit, e.g. '5s' or '2m' (default 25s; 0s disables).
    #[arg(long, default_value = "25s")]
    pub keepalive: String,
    /// Enable TLS with this PEM private key (requires --tls-cert).
    #[arg(long)]
    pub tls_key: Option<String>,
    /// Enable TLS with this PEM certificate (requires --tls-key).
    #[arg(long)]
    pub tls_cert: Option<String>,
    /// Enable TLS with an automatic LetsEncrypt certificate (repeatable).
    #[arg(long)]
    pub tls_domain: Vec<String>,
    /// PEM CA bundle (file or directory) used to validate client certificates (mutual TLS).
    #[arg(long)]
    pub tls_ca: Option<String>,
    /// Alias for --backend.
    #[arg(long)]
    pub proxy: Option<String>,
    /// Generate pid file in the current working directory.
    #[arg(long)]
    pub pid: bool,
    /// Enable verbose logging.
    #[arg(long, short)]
    pub verbose: bool,
}

mod acme;
mod env;
mod handshake;
mod http;
mod log;
mod reverse;
mod session;
mod users;

/// An option that is set and non-empty (Go treats an empty flag/env value as unset).
fn non_empty(v: &Option<String>) -> Option<String> {
    v.clone().filter(|v| !v.is_empty())
}

/// Go's defaults: `--host`/`$HOST` else 0.0.0.0, `--port`/`$PORT` else 8080.
fn listen_addr(args: &ServerArgs) -> (String, String) {
    let or_default =
        |v: &Option<String>, default: &str| non_empty(v).unwrap_or_else(|| default.to_string());
    (
        or_default(&args.host, "0.0.0.0"),
        or_default(&args.port, "8080"),
    )
}

/// Listen like Go's `net.Listen("tcp", host:port)`, with its error text for a port
/// outside 0..=65535.
async fn bind(host: &str, port: &str) -> Result<tokio::net::TcpListener, String> {
    if port.parse::<u64>().is_ok_and(|p| p > 65535) {
        return Err(format!("listen tcp: address {port}: invalid port"));
    }
    tokio::net::TcpListener::bind(format!("{host}:{port}"))
        .await
        .map_err(|e| e.to_string())
}

/// TLS is on when both `--tls-key` and `--tls-cert` are set (`server/server_listen.go:26`).
fn tls_acceptor(args: &ServerArgs) -> Result<Option<tokio_rustls::TlsAcceptor>, String> {
    let (Some(key), Some(cert)) = (non_empty(&args.tls_key), non_empty(&args.tls_cert)) else {
        return Ok(None);
    };
    let ca = non_empty(&args.tls_ca);
    let config = chisel_core::tls::server_config(&key, &cert, ca.as_deref())?;
    if let Some(ca) = &ca {
        info!("Loaded CA path: {ca}");
    }
    Ok(Some(tokio_rustls::TlsAcceptor::from(config)))
}

/// Adds `--tls-domain`'s ACME manager when no key/cert pair is set (`server_listen.go:31-36`),
/// logging its cache directory; the second value is the `Listening on` line's port warning.
fn with_acme(
    args: &ServerArgs,
    tls: Option<session::Tls>,
    port: &str,
) -> (Option<session::Tls>, &'static str) {
    if tls.is_some() || args.tls_domain.is_empty() {
        return (tls, "");
    }
    let settings = acme::Settings::from_env(&|k| std::env::var(k).ok(), &acme::os_user_home);
    let manager = acme::Manager::new(args.tls_domain.clone(), settings);
    (Some(session::Tls::Acme(manager)), acme::port_warning(port))
}

/// `--backend`, with `--proxy` as its alias (`server.go:121-134`).
fn backend(args: &ServerArgs) -> Result<Option<http::Backend>, String> {
    let url = [&args.backend, &args.proxy].into_iter().find_map(non_empty);
    url.map(|u| http::Backend::parse(&u)).transpose()
}

/// Go main.go:181-184: only the `--key` flag warns (not `$CHISEL_KEY`), without a prefix.
fn warn_key_deprecated(args: &ServerArgs) {
    if args.key.as_deref().is_none_or(str::is_empty) {
        return;
    }
    chisel_core::log::print_stamped(
        "Option `--key` is deprecated and will be removed in a future version of chisel.",
    );
    chisel_core::log::print_stamped(
        "Please use `chisel server --keygen /file/path`, followed by `chisel server --keyfile /file/path` to specify the SSH private key",
    );
}

/// Run the server: resolve the host key, listen, and serve until SIGINT/SIGTERM.
pub fn run(args: ServerArgs) -> Result<(), String> {
    // Like Go, --keygen runs before env fallbacks, so $CHISEL_KEY never seeds it.
    if let Some(path) = args.keygen.as_deref().filter(|p| !p.is_empty()) {
        let seed = args.key.as_deref().unwrap_or_default();
        return chisel_core::keys::generate_key_file(path, seed, &mut std::io::stdout());
    }
    warn_key_deprecated(&args);
    let keepalive = chisel_core::duration::parse_duration(&args.keepalive)
        .map_err(|e| format!("invalid value for flag --keepalive: {e}"))?;
    let users = std::sync::Arc::new(users::Users::load(
        args.auth.as_deref(),
        args.authfile.as_deref(),
    )?);
    let key = chisel_core::keys::server_key(args.keyfile.as_deref(), args.key.as_deref(), &|k| {
        std::env::var(k).ok()
    })
    // Go's `server.Errorf` (server/server.go:99,107,111) prefixes `server: `.
    .map_err(|e| format!("server: {e}"))?;
    let backend = backend(&args)?;
    acme::check_exclusive(
        &args.tls_domain,
        args.tls_key.as_deref(),
        args.tls_cert.as_deref(),
    )?;
    let tls = tls_acceptor(&args)?.map(session::Tls::Static);
    let (host, port) = listen_addr(&args);
    if args.pid {
        chisel_core::pid::write_pid_file()?;
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    chisel_core::log::set_verbose(args.verbose);
    runtime.block_on(async {
        tokio::spawn(users.clone().watch());
        if args.reverse {
            info!("Reverse tunnelling enabled");
        }
        info!("Fingerprint {}", key.fingerprint());
        if !users.is_empty() {
            info!("User authentication enabled");
        }
        if backend.is_some() {
            info!("Reverse proxy enabled");
        }
        let (tls, extra) = with_acme(&args, tls, &port);
        let listener = bind(&host, &port).await?;
        let proto = if tls.is_some() { "https" } else { "http" };
        info!("Listening on {proto}://{host}:{port}{extra}");
        session::serve(
            listener,
            &key,
            session::Options {
                keepalive,
                reverse: args.reverse,
                socks5: args.socks5,
                users,
                tls,
                backend,
                ..session::Options::from_env(&|k| std::env::var(k).ok())
            },
            chisel_core::signal::install(),
        )
        .await
    })
}

#[cfg(test)]
mod tests {
    use super::{Config, Server, User};

    /// `Server.AddUser`/`DeleteUser`/`ResetUsers` (`server/server.go:220-246`) act on the
    /// index the SSH handshake authenticates against.
    #[test]
    fn runtime_user_management_reaches_the_live_index() {
        let mut config = Config::default();
        config.key_seed = "users".into();
        config.auth = "pinned:pw".into();
        let server = Server::new(config).unwrap();
        server
            .add_user("alice", "a", &["^10\\.0\\.0\\.1:80$"])
            .unwrap();
        let alice = server.users.authenticate("alice", "a").unwrap();
        assert!(alice.has_access("10.0.0.1:80"));
        assert!(!alice.has_access("10.0.0.2:80"));
        server.delete_user("alice");
        assert!(server.users.get("alice").is_none());
        server
            .reset_users(vec![User::new("bob", "b", [""])])
            .unwrap();
        assert!(server.users.get("pinned").is_none());
        assert!(
            server
                .users
                .authenticate("bob", "b")
                .unwrap()
                .has_access("any:1")
        );
        server.reset_users(Vec::new()).unwrap();
        assert!(server.users.is_empty());
    }
}
