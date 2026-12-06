//! Unprivileged ICMP echo sockets (decision 0007 §4): ICMP and ICMPv6 datagram sockets,
//! which Linux allows to the groups in `net.ipv4.ping_group_range` and macOS to everyone.
//! Windows has no such socket, so ICMP echo is unsupported on Windows servers (v1).

use std::io;
use std::net::{IpAddr, SocketAddr};

use tokio::net::UdpSocket;

/// Whether this process may open an ICMP datagram socket; the reason when it may not.
pub fn available() -> io::Result<()> {
    new(true).map(drop)
}

/// An ICMP (or ICMPv6, for an IPv6 `dst`) datagram socket connected to `dst`: what it
/// sends is an ICMP message, and what it receives the replies from `dst` to it alone.
pub async fn socket(dst: IpAddr) -> io::Result<UdpSocket> {
    let socket = UdpSocket::from_std(new(dst.is_ipv4())?.into())?;
    socket.connect(SocketAddr::new(dst, 0)).await?;
    Ok(socket)
}

#[cfg(not(windows))]
fn new(ipv4: bool) -> io::Result<socket2::Socket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let (domain, protocol) = if ipv4 {
        (Domain::IPV4, Protocol::ICMPV4)
    } else {
        (Domain::IPV6, Protocol::ICMPV6)
    };
    let socket = Socket::new(domain, Type::DGRAM, Some(protocol)).map_err(|e| {
        if e.kind() == io::ErrorKind::PermissionDenied {
            io::Error::new(
                e.kind(),
                format!(
                    "{e}; Linux allows ICMP sockets to the groups in net.ipv4.ping_group_range"
                ),
            )
        } else {
            e
        }
    })?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

#[cfg(windows)]
fn new(_ipv4: bool) -> io::Result<socket2::Socket> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Windows has no unprivileged ICMP sockets",
    ))
}
