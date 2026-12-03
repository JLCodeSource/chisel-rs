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

use socket2::{Domain, Protocol, Socket, Type};

/// A TCP listener on `addr` (`host:port`), dual-stack for a wildcard IPv4 host.
pub async fn tcp(addr: &str) -> io::Result<tokio::net::TcpListener> {
    let listener = tcp_std(addr)?;
    listener.set_nonblocking(true)?;
    tokio::net::TcpListener::from_std(listener)
}

/// Whether a TCP listener could be opened on `addr` right now (Go's listen-then-close probe).
pub fn can_listen_tcp(addr: &str) -> bool {
    tcp_std(addr).is_ok()
}

/// [`tcp`] as a blocking std listener.
pub fn tcp_std(addr: &str) -> io::Result<std::net::TcpListener> {
    first_bound(addr, |a| {
        let socket = bind(a, Type::STREAM, Protocol::TCP)?;
        socket.listen(1024)?;
        Ok(socket.into())
    })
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
        match socket(any, ty, protocol, true) {
            Ok(socket) => return Ok(socket),
            // The port is taken (also by an IPv4-only listener): that is the answer.
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => return Err(e),
            // No usable IPv6 here: IPv4 only, as Go falls back to.
            Err(_) => {}
        }
    }
    socket(addr, ty, protocol, false)
}

/// `[::]:p` for the IPv4 wildcard `0.0.0.0:p`.
fn dual_stack(addr: SocketAddr) -> Option<SocketAddr> {
    match addr {
        SocketAddr::V4(v4) if v4.ip().is_unspecified() => Some(SocketAddr::V6(SocketAddrV6::new(
            Ipv6Addr::UNSPECIFIED,
            v4.port(),
            0,
            0,
        ))),
        _ => None,
    }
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

    /// A taken port is reported, whichever family holds it.
    #[test]
    fn taken_port_cannot_be_listened_on() {
        let held = tcp_std("0.0.0.0:0").unwrap();
        let port = held.local_addr().unwrap().port();
        assert!(!can_listen_tcp(&format!("0.0.0.0:{port}")));
        let v4 = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
        let port = v4.local_addr().unwrap().port();
        assert!(!can_listen_tcp(&format!("0.0.0.0:{port}")));
    }
}
