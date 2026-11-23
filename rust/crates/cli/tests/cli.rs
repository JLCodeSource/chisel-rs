use std::process::{Command, Output};

fn chisel(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_chisel"))
        .args(args)
        .output()
        .expect("run chisel")
}
fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}
fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn version_flags_print_bare_build_version_like_go() {
    for flag in ["--version", "-v"] {
        let o = chisel(&[flag]);
        assert!(o.status.success(), "{flag}: {o:?}");
        assert_eq!(out(&o), "0.0.0-src\n", "{flag}");
    }
}

#[test]
fn root_help_lists_both_commands() {
    let o = chisel(&["--help"]);
    assert!(o.status.success());
    let s = out(&o);
    assert!(s.contains("server") && s.contains("client"), "{s}");
}

// Flag names copied from `go run . server --help` / `client --help` at the repo root.
const SERVER_FLAGS: &[&str] = &[
    "--host",
    "--port",
    "--keygen",
    "--key",
    "--keyfile",
    "--authfile",
    "--auth",
    "--backend",
    "--socks5",
    "--reverse",
    "--keepalive",
    "--tls-key",
    "--tls-cert",
    "--tls-domain",
    "--tls-ca",
    "--proxy",
    "--pid",
    "--verbose",
];
const CLIENT_FLAGS: &[&str] = &[
    "--fingerprint",
    "--auth",
    "--keepalive",
    "--max-retry-count",
    "--min-retry-interval",
    "--max-retry-interval",
    "--proxy",
    "--tls-skip-verify",
    "--tls-ca",
    "--tls-cert",
    "--tls-key",
    "--verbose",
    "--header",
    "--hostname",
    "--sni",
    "--pid",
];

fn assert_help_has_flags(mode: &str, flags: &[&str]) {
    let help = out(&chisel(&[mode, "--help"]));
    for f in flags {
        assert!(help.contains(f), "{mode} --help missing {f}:\n{help}");
    }
}

#[test]
fn server_help_has_every_go_flag() {
    assert_help_has_flags("server", SERVER_FLAGS);
}

#[test]
fn client_help_has_every_go_flag() {
    assert_help_has_flags("client", CLIENT_FLAGS);
    let help = out(&chisel(&["client", "--help"]));
    assert!(help.contains("<server>"), "{help}");
}

#[test]
fn short_flags_parse() {
    // Go: --port/-p and --verbose/-v. Parsing succeeds; running is not implemented yet.
    let o = chisel(&["server", "-p", "9000", "-v"]);
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert!(err(&o).contains("not implemented"), "{}", err(&o));
}

#[test]
fn unimplemented_modes_fail_clearly() {
    let o = chisel(&[
        "client",
        "http://localhost:8080",
        "3000",
        "R:4000:localhost:22",
    ]);
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    let e = err(&o);
    assert!(
        e.contains("chisel client") && e.contains("not implemented"),
        "{e}"
    );
}

#[test]
fn unknown_flag_and_missing_args_are_usage_errors() {
    assert_eq!(chisel(&["server", "--bogus"]).status.code(), Some(2));
    assert_eq!(chisel(&["client"]).status.code(), Some(2));
    assert_eq!(chisel(&["client", "http://x"]).status.code(), Some(2)); // remote required
    assert_eq!(chisel(&["nope"]).status.code(), Some(2));
}
