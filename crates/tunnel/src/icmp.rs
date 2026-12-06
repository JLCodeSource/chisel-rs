//! Unprivileged ICMP echo sockets (decision 0007 §4): ICMP and ICMPv6 datagram sockets,
//! which Linux allows to the groups in `net.ipv4.ping_group_range` and macOS to everyone.
//! Windows has no such socket, so ICMP echo is unsupported on Windows servers (v1).

use std::io;
use std::net::IpAddr;

use tokio::net::UdpSocket;

/// An ICMP (or ICMPv6, for an IPv6 `dst`) datagram socket connected to `dst`.
pub async fn socket(_dst: IpAddr) -> io::Result<UdpSocket> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "not yet"))
}
