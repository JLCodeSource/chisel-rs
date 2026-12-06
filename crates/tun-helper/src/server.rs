//! Serving one client of the helper: who may ask, what it may ask, and the state of its TUNs.

use std::io;
use std::net::IpAddr;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;

use crate::protocol::Cidr;

/// What the helper does to the system; [`crate::linux::Linux`] really does it, and a test
/// double records it.
pub trait Backend {
    /// Create the TUN `name` with `mtu`, up, and return its descriptor. The device goes when the
    /// last descriptor of it closes.
    fn open_tun(&mut self, name: &str, mtu: u32) -> io::Result<OwnedFd>;
    fn add_addr(&mut self, name: &str, addr: IpAddr, len: u8) -> io::Result<()>;
    fn add_route(&mut self, name: &str, prefix: Cidr) -> io::Result<()>;
    fn del_route(&mut self, name: &str, prefix: Cidr) -> io::Result<()>;
}

/// Who may ask, and for what.
#[derive(Debug, Clone)]
pub struct Policy {
    /// The uids that may use the helper (the peer's, from `SO_PEERCRED`).
    pub allowed_uids: Vec<u32>,
    /// Every TUN name starts with this.
    pub name_prefix: String,
    /// TUNs one connection may have open at once.
    pub max_tuns: usize,
    /// Routes one connection may have at once.
    pub max_routes: usize,
}

impl Policy {
    pub fn new(allowed_uids: Vec<u32>) -> Policy {
        Policy {
            allowed_uids,
            name_prefix: "chisel".into(),
            max_tuns: 4,
            max_routes: 256,
        }
    }
}

/// The uid of the process at the other end of `stream`, as the kernel reports it.
pub fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    todo!("{stream:?}")
}

/// Serve `stream` until its peer closes it: check the peer's uid, then answer each command.
/// What the connection added (routes) is removed when it ends.
pub fn serve_connection(
    stream: UnixStream,
    policy: &Policy,
    backend: &mut dyn Backend,
) -> io::Result<()> {
    todo!("{stream:?} {policy:?} {}", backend.add_route("", Cidr { addr: IpAddr::from([0, 0, 0, 0]), len: 0 }).is_ok())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::client::Helper;
    use std::os::fd::AsRawFd;
    use std::sync::{Arc, Mutex};
    use std::thread;

    /// A backend that records what it is asked, and hands out one end of a socketpair as a TUN.
    #[derive(Clone, Default)]
    pub struct Fake {
        pub calls: Arc<Mutex<Vec<String>>>,
        pub ends: Arc<Mutex<Vec<UnixStream>>>,
    }

    impl Backend for Fake {
        fn open_tun(&mut self, name: &str, mtu: u32) -> io::Result<OwnedFd> {
            self.calls.lock().unwrap().push(format!("open-tun {name} {mtu}"));
            let (ours, theirs) = UnixStream::pair()?;
            self.ends.lock().unwrap().push(ours);
            Ok(theirs.into())
        }
        fn add_addr(&mut self, name: &str, addr: IpAddr, len: u8) -> io::Result<()> {
            self.calls.lock().unwrap().push(format!("addr {name} {addr}/{len}"));
            Ok(())
        }
        fn add_route(&mut self, name: &str, prefix: Cidr) -> io::Result<()> {
            self.calls.lock().unwrap().push(format!("route-add {name} {prefix}"));
            Ok(())
        }
        fn del_route(&mut self, name: &str, prefix: Cidr) -> io::Result<()> {
            self.calls.lock().unwrap().push(format!("route-del {name} {prefix}"));
            Ok(())
        }
    }

    fn me() -> u32 {
        unsafe { libc::getuid() }
    }

    /// A client connected to a served connection under `policy`; the backend's record.
    fn connect(policy: Policy) -> (Helper, Fake, thread::JoinHandle<()>) {
        let (client, server) = UnixStream::pair().unwrap();
        let fake = Fake::default();
        let mut backend = fake.clone();
        let handle = thread::spawn(move || {
            let _ = serve_connection(server, &policy, &mut backend);
        });
        (Helper::from_stream(client), fake, handle)
    }

    fn allowing_me() -> Policy {
        Policy::new(vec![me()])
    }

    #[test]
    fn the_peers_uid_is_the_kernels() {
        let (a, b) = UnixStream::pair().unwrap();
        assert_eq!(peer_uid(&a).unwrap(), me());
        assert_eq!(peer_uid(&b).unwrap(), me());
    }

    #[test]
    fn a_peer_not_in_the_allowed_users_is_refused_everything() {
        let (helper, fake, handle) = connect(Policy::new(vec![me() + 1]));
        let error = helper.open_tun("chisel0", 1400).unwrap_err().to_string();
        assert!(error.contains("not allowed"), "{error}");
        drop(helper);
        handle.join().unwrap();
        assert!(fake.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn a_tun_is_created_with_its_mtu_and_its_descriptor_reaches_the_client() {
        let (helper, fake, handle) = connect(allowing_me());
        let fd = helper.open_tun("chisel0", 1400).unwrap();
        assert_eq!(fake.calls.lock().unwrap().as_slice(), ["open-tun chisel0 1400"]);
        // The client's descriptor is the device's other end: a packet the device sends arrives.
        let mut ours = fake.ends.lock().unwrap().pop().unwrap();
        std::io::Write::write_all(&mut ours, b"packet").unwrap();
        let mut got = [0u8; 6];
        let mut theirs = UnixStream::from(fd);
        std::io::Read::read_exact(&mut theirs, &mut got).unwrap();
        assert_eq!(&got, b"packet");
        drop(helper);
        handle.join().unwrap();
    }

    #[test]
    fn addresses_and_routes_apply_only_to_a_tun_this_connection_opened() {
        let (helper, fake, handle) = connect(allowing_me());
        for result in [
            helper.add_route("chisel0", "10.0.0.0/8".parse().unwrap()),
            helper.add_addr("chisel0", "100.70.0.5/32".parse().unwrap()),
        ] {
            assert!(result.unwrap_err().to_string().contains("no tun chisel0"));
        }
        let _fd = helper.open_tun("chisel0", 1400).unwrap();
        helper.add_addr("chisel0", "100.70.0.5/32".parse().unwrap()).unwrap();
        helper.add_route("chisel0", "10.0.0.0/8".parse().unwrap()).unwrap();
        helper.remove_route("chisel0", "10.0.0.0/8".parse().unwrap()).unwrap();
        assert_eq!(
            fake.calls.lock().unwrap().as_slice(),
            [
                "open-tun chisel0 1400",
                "addr chisel0 100.70.0.5/32",
                "route-add chisel0 10.0.0.0/8",
                "route-del chisel0 10.0.0.0/8",
            ]
        );
        drop(helper);
        handle.join().unwrap();
    }

    #[test]
    fn a_name_outside_the_prefix_is_refused_and_nothing_is_created() {
        let (helper, fake, handle) = connect(allowing_me());
        let error = helper.open_tun("eth0", 1400).unwrap_err().to_string();
        assert!(error.contains("name"), "{error}");
        drop(helper);
        handle.join().unwrap();
        assert!(fake.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn a_tun_is_opened_once_and_connections_are_limited() {
        let mut policy = allowing_me();
        policy.max_tuns = 2;
        let (helper, _fake, handle) = connect(policy);
        let _a = helper.open_tun("chisel0", 1400).unwrap();
        let again = helper.open_tun("chisel0", 1400).unwrap_err().to_string();
        assert!(again.contains("already"), "{again}");
        let _b = helper.open_tun("chisel1", 1400).unwrap();
        let third = helper.open_tun("chisel2", 1400).unwrap_err().to_string();
        assert!(third.contains("at most 2"), "{third}");
        drop(helper);
        handle.join().unwrap();
    }

    #[test]
    fn routes_are_limited_per_connection() {
        let mut policy = allowing_me();
        policy.max_routes = 1;
        let (helper, _fake, handle) = connect(policy);
        let _fd = helper.open_tun("chisel0", 1400).unwrap();
        helper.add_route("chisel0", "10.0.0.0/8".parse().unwrap()).unwrap();
        let error = helper
            .add_route("chisel0", "172.16.0.0/12".parse().unwrap())
            .unwrap_err()
            .to_string();
        assert!(error.contains("at most 1"), "{error}");
        drop(helper);
        handle.join().unwrap();
    }

    #[test]
    fn closing_removes_the_routes_and_so_does_a_dropped_connection() {
        let (helper, fake, handle) = connect(allowing_me());
        let _fd = helper.open_tun("chisel0", 1400).unwrap();
        helper.add_route("chisel0", "10.0.0.0/8".parse().unwrap()).unwrap();
        helper.add_route("chisel0", "fd00::/8".parse().unwrap()).unwrap();
        helper.close("chisel0").unwrap();
        let after_close: Vec<String> = fake.calls.lock().unwrap().clone();
        assert!(after_close.contains(&"route-del chisel0 10.0.0.0/8".to_string()));
        assert!(after_close.contains(&"route-del chisel0 fd00::/8".to_string()));
        // The name is free again.
        let _again = helper.open_tun("chisel0", 1400).unwrap();
        helper.add_route("chisel0", "192.168.0.0/16".parse().unwrap()).unwrap();
        drop(helper);
        handle.join().unwrap();
        assert!(fake
            .calls
            .lock()
            .unwrap()
            .contains(&"route-del chisel0 192.168.0.0/16".to_string()));
    }

    #[test]
    fn a_malformed_line_is_an_error_reply_and_the_connection_goes_on() {
        let (helper, _fake, handle) = connect(allowing_me());
        let error = helper.raw("shell rm -rf /\n").unwrap_err().to_string();
        assert!(error.contains("unknown command"), "{error}");
        let _fd = helper.open_tun("chisel0", 1400).unwrap();
        drop(helper);
        handle.join().unwrap();
        let _ = std::io::stdout().as_raw_fd();
    }
}
