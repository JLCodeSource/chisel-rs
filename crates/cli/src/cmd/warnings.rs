//! `--extended` start-up warnings (crs-wwxa.18, B-203): one line for each default of Go chisel
//! that leaves a peer exposed. Without `--extended` nothing is logged, as in Go.

use super::client::ClientArgs;
use super::server::ServerArgs;

/// Whether the command line `argv` names the flag `--name`, `-name`, with or without `=value`:
/// not `$AUTH`, which `clap` folds into the same field.
fn given(argv: &[String], name: &str) -> bool {
    argv.iter()
        .take_while(|a| *a != "--")
        .filter_map(|a| a.strip_prefix("--").or_else(|| a.strip_prefix('-')))
        .any(|a| a.split_once('=').map_or(a, |(flag, _)| flag) == name)
}

fn set(v: &Option<String>) -> bool {
    v.as_deref().is_some_and(|v| !v.is_empty())
}

const AUTH_IN_ARGV: &str = "--auth on the command line is visible in the process list to every \
     local user: set $AUTH or use --authfile instead";

/// Print `warnings` stamped and prefixed with `role`, as the library's own lines are.
fn print(role: &str, warnings: Vec<String>) {
    for warning in warnings {
        chisel_core::log::print_stamped(&format!("{role}: Warning: {warning}"));
    }
}

/// Warn of what `args` leaves exposed, for a server started from this process's command line.
pub fn warn_server(args: &ServerArgs) {
    print(
        "server",
        server(args, &std::env::args().collect::<Vec<_>>()),
    );
}

/// Warn of what `args` leaves exposed, for a client started from this process's command line.
pub fn warn_client(args: &ClientArgs) {
    print(
        "client",
        client(args, &std::env::args().collect::<Vec<_>>()),
    );
}

/// The warnings for a server started with `args` from `argv`.
pub fn server(args: &ServerArgs, argv: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    if !args.extended {
        return out;
    }
    if !set(&args.auth) && !set(&args.authfile) && !set(&args.identities) {
        out.push(
            "no --auth, --authfile or --identities: every client may connect; \
             set $AUTH, --authfile or --identities"
                .to_owned(),
        );
    }
    if given(argv, "auth") && set(&args.auth) {
        out.push(AUTH_IN_ARGV.to_owned());
    }
    if set(&args.tls_key) != set(&args.tls_cert) {
        out.push(
            "only one of --tls-key and --tls-cert is set, so TLS is off and traffic is \
             in the clear: set both"
                .to_owned(),
        );
    }
    out
}

/// The warnings for a client started with `args` from `argv`.
pub fn client(args: &ClientArgs, argv: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    if !args.extended {
        return out;
    }
    if !set(&args.fingerprint) {
        out.push(
            "no --fingerprint: the server's host key is not checked, so anyone on the path \
             can pose as it; set --fingerprint"
                .to_owned(),
        );
    }
    if given(argv, "auth") && set(&args.auth) {
        out.push(AUTH_IN_ARGV.to_owned());
    }
    if args.tls_skip_verify {
        out.push(
            "--tls-skip-verify: the server's certificate is not checked; use --tls-ca".to_owned(),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| (*a).to_owned()).collect()
    }

    #[test]
    fn auth_is_on_the_command_line_only_when_the_flag_is_named() {
        assert!(given(&argv(&["server", "--auth", "u:p"]), "auth"));
        assert!(given(&argv(&["server", "-auth=u:p"]), "auth"));
        assert!(!given(&argv(&["server", "--authfile", "f"]), "auth"));
        assert!(!given(&argv(&["server", "--", "--auth"]), "auth"));
        assert!(!given(&argv(&["server"]), "auth"));
    }
}
