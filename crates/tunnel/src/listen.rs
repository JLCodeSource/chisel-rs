//! Listening sockets bound the way Go's `net.Listen` binds them.
//!
//! For a wildcard IPv4 address (`0.0.0.0`, chisel's default host) Go opens a dual-stack
//! socket: `AF_INET6` with `IPV6_V6ONLY` off (`net/ipsock_posix.go` `favoriteAddrFamily`),
//! so IPv6 clients (`::1`) reach it as well as IPv4 ones. Rust's std binds an IPv4-only
//! socket there. Every listener chisel opens goes through here (B-111).
//!
//! A dual-stack socket reports IPv4 peers as `::ffff:a.b.c.d`; anything that logs or
//! compares a peer address should use `IpAddr::to_canonical`, as Go prints `a.b.c.d`.

use std::io;
use std::net::{Ipv6Addr, SocketAddr, SocketAddrV6, ToSocketAddrs};

use chisel_core::remote::Remote;
use socket2::{Domain, Protocol, Socket, Type};

/// A TCP listener on `addr` (`host:port`), dual-stack for a wildcard IPv4 host.
pub async fn tcp(addr: &str) -> io::Result<tokio::net::TcpListener> {
    let listener = tcp_std(addr)?;
    listener.set_nonblocking(true)?;
    tokio::net::TcpListener::from_std(listener)
}

/// Go's `Remote.CanListen` (`share/settings/remote.go:254-277`): can `remote`'s local
/// address be listened on right now, for its protocol? The client probes its forward
/// remotes with it, the server a client's reverse ones.
pub fn can_listen(remote: &Remote) -> bool {
    let addr = remote.local();
    match remote.local_proto.as_str() {
        "tcp" => tcp_std(&addr).is_ok(),
        "udp" => udp_std(&addr).is_ok(),
        _ => false,
    }
}

/// [`tcp`] as a blocking std listener.
pub fn tcp_std(addr: &str) -> io::Result<std::net::TcpListener> {
    first_bound(addr, |a| {
        let socket = bind(a, Type::STREAM, Protocol::TCP)?;
        socket.listen(1024)?;
        Ok(socket.into())
    })
}

/// A UDP socket listening on `addr` (`host:port`), dual-stack for a wildcard host
/// (Go's `net.ListenUDP`). Replies go to the address `recv_from` reported, as received:
/// an IPv4 client on a dual-stack socket is `::ffff:a.b.c.d`, which that socket can answer.
pub async fn udp(addr: &str) -> io::Result<tokio::net::UdpSocket> {
    let socket = udp_std(addr)?;
    socket.set_nonblocking(true)?;
    let socket = tokio::net::UdpSocket::from_std(socket)?;
    // As every UDP socket chisel binds (Go's too): no WSAECONNRESET on Windows (crs-k84).
    crate::udp::quiet_icmp_errors(&socket)?;
    Ok(socket)
}

/// [`udp`] as a blocking std socket.
pub fn udp_std(addr: &str) -> io::Result<std::net::UdpSocket> {
    first_bound(addr, |a| Ok(bind(a, Type::DGRAM, Protocol::UDP)?.into()))
}

/// Binds the first address `addr` resolves to that binds, like std's `bind`.
fn first_bound<T>(addr: &str, bind: impl Fn(SocketAddr) -> io::Result<T>) -> io::Result<T> {
    let mut last = None;
    for a in addr.to_socket_addrs()? {
        match bind(a) {
            Ok(bound) => return Ok(bound),
            Err(e) => last = Some(e),
        }
    }
    Err(last
        .unwrap_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no address to listen on")))
}

/// A socket bound to `addr`; for `0.0.0.0:p`, a dual-stack `[::]:p` if this host has IPv6.
fn bind(addr: SocketAddr, ty: Type, protocol: Protocol) -> io::Result<Socket> {
    if let Some(any) = dual_stack(addr) {
        // Linux refuses a dual-stack bind while an IPv4-only socket holds the port; macOS
        // and Windows let it through beside that socket. Probe the IPv4 side first so a
        // port held by either family is taken everywhere (no sharing, no stolen traffic).
        if addr.is_ipv4()
            && let Err(e) = socket(addr, ty, protocol, false)
            && e.kind() == io::ErrorKind::AddrInUse
        {
            return Err(e);
        }
        match socket(any, ty, protocol, true) {
            Ok(socket) => return Ok(socket),
            // The port is taken (also by a dual-stack listener): that is the answer.
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => return Err(e),
            // No usable IPv6 here: IPv4 only, as Go falls back to.
            Err(_) => {}
        }
    }
    socket(addr, ty, protocol, false)
}

/// The dual-stack `[::]:p` for a wildcard address: Go treats both `0.0.0.0` and `::` that way.
fn dual_stack(addr: SocketAddr) -> Option<SocketAddr> {
    addr.ip()
        .is_unspecified()
        .then(|| SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, addr.port(), 0, 0)))
}

fn socket(addr: SocketAddr, ty: Type, protocol: Protocol, dual: bool) -> io::Result<Socket> {
    let socket = Socket::new(Domain::for_address(addr), ty, Some(protocol))?;
    if dual {
        socket.set_only_v6(false)?;
    }
    // As std's TcpListener::bind (and Go) do on Unix; on Windows it would allow port theft.
    #[cfg(not(windows))]
    if ty == Type::STREAM {
        socket.set_reuse_address(true)?;
    }
    socket.bind(&addr.into())?;
    Ok(socket)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has_ipv6() -> bool {
        std::net::TcpListener::bind("[::1]:0").is_ok()
    }

    /// The default host listens on both families, as Go's wildcard listener does.
    #[test]
    fn wildcard_tcp_listener_takes_ipv4_and_ipv6_clients() {
        let listener = tcp_std("0.0.0.0:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        if has_ipv6() {
            std::net::TcpStream::connect(("::1", port)).unwrap();
        }
    }

    /// A specific address stays as asked: loopback IPv4 is not reachable over IPv6.
    #[test]
    fn specific_host_is_not_widened() {
        let listener = tcp_std("127.0.0.1:0").unwrap();
        assert!(listener.local_addr().unwrap().is_ipv4());
    }

    /// A wildcard UDP socket answers each client in its own family.
    #[test]
    fn wildcard_udp_socket_answers_ipv4_and_ipv6_clients() {
        let server = udp_std("0.0.0.0:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let mut clients = vec![std::net::UdpSocket::bind("127.0.0.1:0").unwrap()];
        if has_ipv6() {
            clients.push(std::net::UdpSocket::bind("[::1]:0").unwrap());
        }
        for client in clients {
            let target = if client.local_addr().unwrap().is_ipv4() {
                "127.0.0.1"
            } else {
                "::1"
            };
            client.send_to(b"ping", (target, port)).unwrap();
            let mut buf = [0u8; 8];
            let (n, from) = server.recv_from(&mut buf).unwrap();
            server.send_to(&buf[..n], from).unwrap();
            client
                .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                .unwrap();
            let n = client.recv(&mut buf).unwrap();
            assert_eq!(&buf[..n], b"ping");
        }
    }

    /// A taken port is reported, whichever family holds it.
    #[test]
    fn taken_port_cannot_be_listened_on() {
        let held = tcp_std("0.0.0.0:0").unwrap();
        let port = held.local_addr().unwrap().port();
        assert!(tcp_std(&format!("0.0.0.0:{port}")).is_err());
        let v4 = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
        let port = v4.local_addr().unwrap().port();
        assert!(tcp_std(&format!("0.0.0.0:{port}")).is_err());
    }
}
