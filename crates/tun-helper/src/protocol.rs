//! The helper's commands and replies: one text line each, at most [`MAX_LINE`] bytes.
//!
//! ```text
//! open-tun <name> <mtu>        create the TUN <name> with this MTU, up; the reply carries its fd
//! addr <name> <address>/<len>  give the TUN an address
//! route-add <name> <prefix>    route a prefix through the TUN
//! route-del <name> <prefix>    remove such a route
//! close <name>                 remove the routes this connection added and forget the TUN
//! ```
//!
//! A reply is `ok` or `err <why>`.

use std::fmt;
use std::net::IpAddr;

/// The longest command or reply line, newline included.
pub const MAX_LINE: usize = 256;
/// The lowest and highest MTU a TUN may be given.
pub const MTU_RANGE: std::ops::RangeInclusive<u32> = 576..=9000;
/// The longest interface name (`IFNAMSIZ` less the terminating NUL).
pub const MAX_NAME: usize = 15;

/// An address and prefix length: `10.0.0.0/8`, `fd00::/8`, an address as `/32` or `/128`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cidr {
    pub addr: IpAddr,
    pub len: u8,
}

impl fmt::Display for Cidr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.addr, self.len)
    }
}

impl std::str::FromStr for Cidr {
    type Err = ProtocolError;
    fn from_str(text: &str) -> Result<Cidr, ProtocolError> {
        parse_cidr(text)
    }
}

/// One request of the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    OpenTun { name: String, mtu: u32 },
    Addr { name: String, cidr: Cidr },
    RouteAdd { name: String, prefix: Cidr },
    RouteDel { name: String, prefix: Cidr },
    Close { name: String },
}

/// Why a line is not a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolError(pub String);

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProtocolError {}

/// Parse a `a.b.c.d/n` or `x::y/n` prefix or interface address.
pub fn parse_cidr(text: &str) -> Result<Cidr, ProtocolError> {
    todo!("{text}")
}

/// Parse one command line (without its newline).
pub fn parse(line: &str) -> Result<Command, ProtocolError> {
    todo!("{line}")
}

/// Whether `name` is an interface name the helper will touch: at most [`MAX_NAME`] bytes of
/// letters, digits, `-`, `_` and `.`, and starting with `prefix` (so it can never name `eth0`).
pub fn valid_name(name: &str, prefix: &str) -> Result<(), ProtocolError> {
    todo!("{name} {prefix}")
}

impl Command {
    /// The command's line, newline included.
    pub fn encode(&self) -> String {
        todo!()
    }
}

/// The helper's answer to one command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Ok,
    Err(String),
}

impl Reply {
    pub fn encode(&self) -> String {
        todo!()
    }

    pub fn parse(line: &str) -> Result<Reply, ProtocolError> {
        todo!("{line}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cidr(s: &str) -> Cidr {
        parse_cidr(s).unwrap()
    }

    #[test]
    fn every_command_parses_and_encodes_back() {
        for line in [
            "open-tun chisel0 1400",
            "addr chisel0 100.70.0.5/32",
            "addr chisel0 fd7a:1::5/128",
            "route-add chisel0 10.0.0.0/8",
            "route-del chisel0 fd00::/8",
            "close chisel0",
        ] {
            let command = parse(line).unwrap_or_else(|e| panic!("{line}: {e}"));
            assert_eq!(command.encode(), format!("{line}\n"));
        }
    }

    #[test]
    fn commands_carry_their_arguments() {
        assert_eq!(
            parse("open-tun chisel0 1400").unwrap(),
            Command::OpenTun {
                name: "chisel0".into(),
                mtu: 1400
            }
        );
        assert_eq!(
            parse("route-add chisel0 10.0.0.0/8").unwrap(),
            Command::RouteAdd {
                name: "chisel0".into(),
                prefix: cidr("10.0.0.0/8")
            }
        );
    }

    #[test]
    fn malformed_commands_are_refused_with_a_reason() {
        for (line, why) in [
            ("", "empty"),
            ("shell chisel0", "unknown command"),
            ("open-tun chisel0", "takes a name and an mtu"),
            ("open-tun chisel0 1400 extra", "takes a name and an mtu"),
            ("open-tun chisel0 100", "mtu"),
            ("open-tun chisel0 99999", "mtu"),
            ("open-tun chisel0 big", "mtu"),
            ("route-add chisel0 10.0.0.0", "prefix"),
            ("route-add chisel0 10.0.0.0/33", "prefix"),
            ("route-add chisel0 ::/129", "prefix"),
            ("route-add chisel0 not-an-ip/8", "prefix"),
            ("addr chisel0 10.0.0.1", "prefix"),
            ("close", "takes a name"),
        ] {
            let error = parse(line).expect_err(line).to_string();
            assert!(error.contains(why), "{line:?}: {error}");
        }
    }

    #[test]
    fn host_bits_of_a_route_prefix_are_cleared() {
        assert_eq!(cidr("10.1.2.3/8").to_string(), "10.0.0.0/8");
        assert_eq!(cidr("fd00:1::5/16").to_string(), "fd00::/16");
        // An interface address keeps its host bits: only routes are masked by the caller.
        assert_eq!(cidr("100.70.0.5/32").to_string(), "100.70.0.5/32");
    }

    #[test]
    fn names_must_start_with_the_prefix_and_be_plain() {
        assert!(valid_name("chisel0", "chisel").is_ok());
        assert!(valid_name("chisel-vpn_1.a", "chisel").is_ok());
        for name in [
            "eth0",
            "",
            "chisel/../x",
            "chisel 0",
            "chisel0;rm",
            "chisel-0123456789",
            "chisel\n0",
        ] {
            assert!(valid_name(name, "chisel").is_err(), "{name:?}");
        }
    }

    #[test]
    fn replies_round_trip() {
        assert_eq!(Reply::Ok.encode(), "ok\n");
        assert_eq!(Reply::parse("ok").unwrap(), Reply::Ok);
        let err = Reply::Err("not allowed".into());
        assert_eq!(err.encode(), "err not allowed\n");
        assert_eq!(Reply::parse("err not allowed").unwrap(), err);
        assert!(Reply::parse("maybe").is_err());
    }
}
