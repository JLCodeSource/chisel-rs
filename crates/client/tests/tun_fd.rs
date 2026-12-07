//! crs-a30v: a TUN that someone else opened becomes the VPN's packet device: the descriptor
//! the TUN helper returns (`Helper::open_tun`), or one a launcher passed down (`--vpn-tun-fd`).
#![cfg(all(feature = "vpn", target_os = "linux"))]

use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixDatagram;

use chisel_client::vpn::{Tun, TunError};

/// The helper's descriptor, with the name and MTU it was asked for, is a device whose
/// setup commands are the same as for one the client opened itself.
#[tokio::test]
async fn a_helpers_fd_becomes_the_packet_device() {
    let (_kernel, ours) = UnixDatagram::pair().unwrap();
    let tun = Tun::from_fd("chisel0", 1400, OwnedFd::from(ours)).unwrap();
    assert_eq!((tun.name(), tun.mtu()), ("chisel0", 1400));
    let (_device, _tasks) = tun.into_device(16).unwrap();
}

/// A descriptor that is not a TUN is refused by name, and it stays the caller's: the client
/// works on a duplicate.
#[test]
fn an_inherited_fd_that_is_not_a_tun_is_refused() {
    let (ours, theirs) = UnixDatagram::pair().unwrap();
    let error = Tun::from_inherited_fd(ours.as_raw_fd()).unwrap_err();
    assert!(
        matches!(error, TunError::NotATun { fd } if fd == ours.as_raw_fd()),
        "{error}"
    );
    assert!(error.to_string().contains("not a TUN device"), "{error}");
    ours.send(b"still open")
        .expect("the fd is still the caller's");
    let mut buf = [0u8; 16];
    assert_eq!(theirs.recv(&mut buf).unwrap(), 10);
}

/// A number that is no open descriptor says which.
#[test]
fn an_fd_that_is_not_open_is_refused() {
    let error = Tun::from_inherited_fd(4000).unwrap_err();
    assert!(matches!(error, TunError::Io { .. }), "{error}");
    assert!(error.to_string().contains("fd 4000"), "{error}");
}
