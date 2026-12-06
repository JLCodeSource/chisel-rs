//! The Linux backend: `/dev/net/tun` for the device, `ip` for addresses and routes.

use std::io;
use std::net::IpAddr;
use std::os::fd::OwnedFd;

use crate::protocol::Cidr;
use crate::server::Backend;

/// Does the real thing; needs `CAP_NET_ADMIN`.
#[derive(Debug, Default)]
pub struct Linux;

impl Backend for Linux {
    fn open_tun(&mut self, name: &str, mtu: u32) -> io::Result<OwnedFd> {
        todo!("{name} {mtu}")
    }
    fn add_addr(&mut self, name: &str, addr: IpAddr, len: u8) -> io::Result<()> {
        todo!("{name} {addr} {len}")
    }
    fn add_route(&mut self, name: &str, prefix: Cidr) -> io::Result<()> {
        todo!("{name} {prefix}")
    }
    fn del_route(&mut self, name: &str, prefix: Cidr) -> io::Result<()> {
        todo!("{name} {prefix}")
    }
}
