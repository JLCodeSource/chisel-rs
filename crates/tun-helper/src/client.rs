//! The unprivileged side: ask the helper for a TUN, and get its descriptor.

use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Mutex;

use crate::protocol::Cidr;

/// A connection to the helper. Each call is one command and waits for its reply.
#[derive(Debug)]
pub struct Helper {
    stream: Mutex<UnixStream>,
}

impl Helper {
    /// Connect to the helper's socket.
    pub fn connect(path: impl AsRef<Path>) -> io::Result<Helper> {
        todo!("{}", path.as_ref().display())
    }

    /// A helper over an already connected stream (a test's socketpair).
    pub fn from_stream(stream: UnixStream) -> Helper {
        Helper {
            stream: Mutex::new(stream),
        }
    }

    /// Have the helper create the TUN `name` with `mtu`, and return its descriptor.
    pub fn open_tun(&self, name: &str, mtu: u32) -> io::Result<OwnedFd> {
        todo!("{name} {mtu}")
    }

    pub fn add_addr(&self, name: &str, cidr: Cidr) -> io::Result<()> {
        todo!("{name} {cidr}")
    }

    pub fn add_route(&self, name: &str, prefix: Cidr) -> io::Result<()> {
        todo!("{name} {prefix}")
    }

    pub fn remove_route(&self, name: &str, prefix: Cidr) -> io::Result<()> {
        todo!("{name} {prefix}")
    }

    /// Remove the routes the helper added for `name` and forget it; the device itself goes when
    /// the descriptor is closed.
    pub fn close(&self, name: &str) -> io::Result<()> {
        todo!("{name}")
    }

    /// Send `line` as it is and return the helper's reply (for tests of malformed input).
    pub fn raw(&self, line: &str) -> io::Result<Option<OwnedFd>> {
        todo!("{line}")
    }
}
