//! A real TUN through the Linux backend. Needs `CAP_NET_ADMIN` and `/dev/net/tun`: it skips,
//! saying why, when the process has neither (CI runs it under sudo, see tun-helper.yml).

#![cfg(target_os = "linux")]

use chisel_tun_helper::linux::Linux;
use chisel_tun_helper::server::Backend;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::process::Command;

fn skip_reason() -> Option<&'static str> {
    if unsafe { libc::geteuid() } != 0 {
        return Some("not root (CAP_NET_ADMIN is needed to create a TUN)");
    }
    if !std::path::Path::new("/dev/net/tun").exists() {
        return Some("/dev/net/tun does not exist");
    }
    None
}

fn ip(args: &[&str]) -> String {
    let out = Command::new("ip").args(args).output().expect("run ip");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_tun_gets_its_mtu_address_and_routes_and_they_go_with_it() {
    if let Some(why) = skip_reason() {
        eprintln!("SKIPPED real_tun: {why}");
        return;
    }
    let mut linux = Linux;
    let fd = linux.open_tun("chiseltest0", 1380).unwrap();
    assert!(fd.as_raw_fd() >= 0);
    linux
        .add_addr("chiseltest0", "100.99.0.2".parse().unwrap(), 32)
        .unwrap();
    linux
        .add_route("chiseltest0", "10.99.0.0/16".parse().unwrap())
        .unwrap();
    let link = ip(&["link", "show", "chiseltest0"]);
    assert!(link.contains("mtu 1380"), "{link}");
    assert!(ip(&["route", "show", "dev", "chiseltest0"]).contains("10.99.0.0/16"));
    linux
        .del_route("chiseltest0", "10.99.0.0/16".parse().unwrap())
        .unwrap();
    assert!(!ip(&["route", "show", "dev", "chiseltest0"]).contains("10.99.0.0/16"));
    drop(fd);
    let mut buf = String::new();
    let _ = std::io::empty().read_to_string(&mut buf);
    assert!(
        !ip(&["link", "show"]).contains("chiseltest0"),
        "the device goes with its last descriptor"
    );
}
