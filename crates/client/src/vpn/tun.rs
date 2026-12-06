//! A user-owned TUN on Linux as the VPN's packet device (decision 0007 §8, crs-10g.4): an
//! admin creates the device once (`sudo ip tuntap add dev tun7 mode tun user $USER`), and the
//! client opens it by name with no privileges and carries its packets.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vpn::{Route, VpnSetup, packet_device};
    use std::io;
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixDatagram;
    use std::time::Duration;

    fn setup(mtu: usize) -> VpnSetup {
        VpnSetup {
            address4: Some("100.64.1.2".parse().unwrap()),
            address6: Some("fd00:64::2".parse().unwrap()),
            routes: vec![
                "10.0.0.0/8".parse::<Route>().unwrap(),
                "fd00::/8".parse::<Route>().unwrap(),
            ],
            mtu,
            dns: vec![],
        }
    }

    fn packet(tag: u8, len: usize) -> Vec<u8> {
        let mut p = vec![tag; len];
        p[0] = 0x45;
        p
    }

    #[test]
    fn names_are_checked_before_the_kernel_is_asked() {
        for ok in ["tun0", "chisel-vpn", "a", "123456789012345"] {
            assert!(check_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", "1234567890123456", "a/b", "tun 0", "tun\n", "nul\0"] {
            let err = check_name(bad).unwrap_err();
            assert!(
                matches!(err, TunError::InvalidName { .. }),
                "{bad:?}: {err}"
            );
            assert!(err.to_string().starts_with("invalid TUN name"), "{err}");
        }
    }

    /// The errors say what to run: EPERM is a missing device or one that is not the
    /// user's (the kernel cannot tell which to an unprivileged process).
    #[test]
    fn open_errors_say_what_to_run() {
        let eperm = explain(
            "tun7",
            Stage::Attach,
            io::Error::from_raw_os_error(libc::EPERM),
        );
        assert!(
            matches!(eperm, TunError::PermissionDenied { .. }),
            "{eperm}"
        );
        let text = eperm.to_string();
        for want in [
            "cannot open TUN tun7",
            "does not exist, or is not owned by you",
            "sudo ip tuntap add dev tun7 mode tun user $USER",
            "sudo ip link set dev tun7 up",
        ] {
            assert!(text.contains(want), "{want}: {text}");
        }
        let eacces = explain(
            "tun7",
            Stage::Control,
            io::Error::from_raw_os_error(libc::EACCES),
        );
        assert!(eacces.to_string().contains("/dev/net/tun"), "{eacces}");
        let missing = explain(
            "tun7",
            Stage::Control,
            io::Error::from_raw_os_error(libc::ENOENT),
        );
        assert!(matches!(missing, TunError::NoTunModule(_)), "{missing}");
        assert!(
            missing.to_string().contains("sudo modprobe tun"),
            "{missing}"
        );
        let busy = explain(
            "tun7",
            Stage::Attach,
            io::Error::from_raw_os_error(libc::EBUSY),
        );
        assert!(
            busy.to_string()
                .contains("tun7 is in use by another process"),
            "{busy}"
        );
        let other = explain(
            "tun7",
            Stage::Attach,
            io::Error::from_raw_os_error(libc::EIO),
        );
        assert!(matches!(other, TunError::Io { .. }), "{other}");
        assert!(
            other.to_string().starts_with("cannot open TUN tun7: "),
            "{other}"
        );
    }

    /// 0007 §8: the adapter applies the setup: addresses, the MTU when the device's is
    /// larger than the channel's, and routes; the server's own address stays off them.
    #[test]
    fn the_setup_becomes_ip_commands() {
        assert_eq!(
            commands("tun7", 1500, &setup(1400)),
            [
                "ip addr add 100.64.1.2/32 dev tun7",
                "ip addr add fd00:64::2/128 dev tun7",
                "ip link set dev tun7 mtu 1400",
                "ip route add 10.0.0.0/8 dev tun7",
                "ip route add fd00::/8 dev tun7",
            ]
        );
        let lines = commands("tun7", 1400, &setup(1400));
        assert!(!lines.iter().any(|l| l.contains("mtu")), "{lines:?}");
        let lines = commands("tun7", 1280, &setup(1400));
        assert!(
            !lines.iter().any(|l| l.contains("mtu")),
            "a smaller device MTU is fine"
        );
        let mut bare = setup(1400);
        bare.address6 = None;
        bare.routes.clear();
        assert_eq!(
            commands("tun7", 1400, &bare),
            ["ip addr add 100.64.1.2/32 dev tun7"]
        );
    }

    #[test]
    fn an_mtu_warning_names_the_fix() {
        assert_eq!(
            mtu_warning("tun7", 1500, 1400),
            Some(
                "TUN tun7 has MTU 1500 but the VPN carries 1400; packets above that are dropped: \
             run `sudo ip link set dev tun7 mtu 1400`"
                    .to_owned()
            )
        );
        assert_eq!(mtu_warning("tun7", 1400, 1400), None);
        assert_eq!(mtu_warning("tun7", 1280, 1400), None);
    }

    /// The pump, on a datagram socket pair standing in for the TUN fd: packets read from
    /// the device reach the VPN, and packets from the VPN are written to it.
    #[tokio::test]
    async fn packets_are_pumped_both_ways() {
        let (kernel, ours) = UnixDatagram::pair().unwrap();
        let tun = Tun::from_fd("tun7".into(), 1400, OwnedFd::from(ours)).unwrap();
        let (device, end) = packet_device(8);
        let _tasks = tun.pump(end);
        // From the "kernel" into the VPN.
        kernel.send(&packet(1, 60)).unwrap();
        kernel.send(&packet(2, 1400)).unwrap();
        let first =
            tokio::time::timeout(Duration::from_secs(5), device.to_tunnel.lock().await.recv())
                .await
                .unwrap()
                .unwrap();
        assert_eq!(first, packet(1, 60));
        let second = device.to_tunnel.lock().await.recv().await.unwrap();
        assert_eq!(second, packet(2, 1400));
        // From the VPN to the "kernel".
        device.from_tunnel.send(packet(3, 100)).await.unwrap();
        kernel
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut buf = [0u8; 2048];
        let n = kernel.recv(&mut buf).unwrap();
        assert_eq!(&buf[..n], packet(3, 100).as_slice());
    }

    #[test]
    fn a_missing_device_is_explained_not_created() {
        // Run as root, opening would create the device (the kernel allows it).
        if unsafe { libc::geteuid() } == 0 {
            eprintln!("skipped: running as root, where a TUN can be created");
            return;
        }
        let err = Tun::open("chisel-none0").unwrap_err();
        assert!(
            matches!(
                err,
                TunError::PermissionDenied { .. } | TunError::NoTunModule(_)
            ),
            "{err}"
        );
        assert!(err.to_string().contains("sudo"), "{err}");
    }

    /// A real device, made by the admin step of the `tun` CI job: set `CHISEL_TEST_TUN` to
    /// its name, with `10.77.0.1/24` on it and up. Without it the test skips.
    #[tokio::test]
    async fn a_real_tun_carries_packets_both_ways() {
        let Ok(name) = std::env::var("CHISEL_TEST_TUN") else {
            eprintln!(
                "skipped: CHISEL_TEST_TUN is not set (an admin creates the device: \
                 sudo ip tuntap add dev NAME mode tun user $USER; \
                 sudo ip addr add 10.77.0.1/24 dev NAME; sudo ip link set NAME up)"
            );
            return;
        };
        let tun = Tun::open(&name).unwrap();
        assert!(tun.mtu() >= 576, "{}", tun.mtu());
        let (device, end) = packet_device(16);
        let _tasks = tun.pump(end);
        // The kernel sends a datagram to an address on the device's subnet: it arrives.
        let sock = std::net::UdpSocket::bind("10.77.0.1:0").unwrap();
        sock.send_to(b"ping", "10.77.0.2:9").unwrap();
        let got =
            tokio::time::timeout(Duration::from_secs(5), device.to_tunnel.lock().await.recv())
                .await
                .expect("a packet from the kernel")
                .unwrap();
        assert_eq!(got[0] >> 4, 4, "an IPv4 packet with no packet-info header");
        assert_eq!(&got[16..20], &[10, 77, 0, 2], "to the peer address");
        // A packet we write is delivered to the socket that is bound for it.
        let port = sock.local_addr().unwrap().port();
        let reply = ipv4_udp([10, 77, 0, 2], [10, 77, 0, 1], 9, port, b"pong");
        device.from_tunnel.send(reply).await.unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut buf = [0u8; 64];
        let (n, from) = sock.recv_from(&mut buf).unwrap();
        assert_eq!((&buf[..n], from.port()), (&b"pong"[..], 9));
    }

    /// An IPv4/UDP packet with a valid header checksum and no UDP checksum.
    fn ipv4_udp(src: [u8; 4], dst: [u8; 4], sport: u16, dport: u16, data: &[u8]) -> Vec<u8> {
        let total = 20 + 8 + data.len();
        let mut p = vec![0x45, 0];
        p.extend_from_slice(&u16::try_from(total).unwrap().to_be_bytes());
        p.extend_from_slice(&[0, 0, 0x40, 0, 64, 17, 0, 0]);
        p.extend_from_slice(&src);
        p.extend_from_slice(&dst);
        let sum = !p[..20]
            .chunks(2)
            .fold(0u32, |a, w| a + u32::from(u16::from_be_bytes([w[0], w[1]])));
        let sum = (sum & 0xffff) + (sum >> 16);
        let sum = !(((sum & 0xffff) + (sum >> 16)) as u16);
        p[10..12].copy_from_slice(&sum.to_be_bytes());
        p.extend_from_slice(&sport.to_be_bytes());
        p.extend_from_slice(&dport.to_be_bytes());
        p.extend_from_slice(&u16::try_from(8 + data.len()).unwrap().to_be_bytes());
        p.extend_from_slice(&[0, 0]);
        p.extend_from_slice(data);
        p
    }
}
