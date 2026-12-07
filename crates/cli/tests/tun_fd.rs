//! crs-a30v, decision 0007 §9: `chisel client --extended --vpn-tun-fd N` runs the VPN over a
//! TUN descriptor a launcher (or the TUN helper's client) passed down. Linux, `vpn` feature.
#![cfg(all(feature = "vpn", target_os = "linux"))]

use std::os::unix::net::UnixStream;
use std::process::{Command, Output, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_chisel");

fn chisel(args: &[&str]) -> Output {
    Command::new(BIN).args(args).output().expect("run chisel")
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// An extension flag needs `--extended`, like the others, and is a usage error naming both.
#[test]
fn vpn_tun_fd_needs_extended() {
    let o = chisel(&["client", "--vpn-tun-fd", "3", "http://127.0.0.1:1"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        err(&o).contains("flag --vpn-tun-fd requires --extended"),
        "{}",
        err(&o)
    );
}

/// A TUN device and the userspace proxies are two ways to carry the VPN, not both.
#[test]
fn vpn_tun_fd_excludes_the_userspace_proxies() {
    for proxy in ["--vpn-socks", "--vpn-http"] {
        let o = chisel(&[
            "client",
            "--extended",
            "--vpn-tun-fd",
            "3",
            proxy,
            "1080",
            "http://127.0.0.1:1",
        ]);
        assert_eq!(o.status.code(), Some(1), "{proxy}");
        assert!(
            err(&o).contains("flag --vpn-tun-fd cannot be used with --vpn-socks or --vpn-http"),
            "{}",
            err(&o)
        );
    }
}

/// The descriptor is checked before the client connects: one that is no TUN, and one that is
/// not open, each fail at start-up naming the descriptor.
#[test]
fn a_descriptor_that_is_no_tun_fails_at_start_up() {
    // stdin is a Unix socket: descriptor 0.
    let (ours, _theirs) = UnixStream::pair().unwrap();
    let o = Command::new(BIN)
        .args([
            "client",
            "--extended",
            "--vpn-tun-fd",
            "0",
            "http://127.0.0.1:1",
        ])
        .stdin(Stdio::from(std::os::fd::OwnedFd::from(ours)))
        .output()
        .expect("run chisel");
    assert_eq!(o.status.code(), Some(1), "{}", err(&o));
    assert!(err(&o).contains("fd 0 is not a TUN device"), "{}", err(&o));
    let o = chisel(&[
        "client",
        "--extended",
        "--vpn-tun-fd",
        "200",
        "http://127.0.0.1:1",
    ]);
    assert_eq!(o.status.code(), Some(1));
    assert!(err(&o).contains("fd 200"), "{}", err(&o));
}

/// A VPN over a descriptor is a thing to run on its own: no remote is needed.
#[test]
fn vpn_tun_fd_needs_no_remote() {
    let o = chisel(&[
        "client",
        "--extended",
        "--vpn-tun-fd",
        "200",
        "http://127.0.0.1:1",
    ]);
    assert!(
        !err(&o).contains("Usage:"),
        "it must not be a usage error: {}",
        err(&o)
    );
}
