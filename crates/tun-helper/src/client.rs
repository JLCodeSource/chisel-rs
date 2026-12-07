//! The unprivileged side: ask the helper for a TUN, and get its descriptor.

use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Mutex;

use crate::fdpass::recv_with_fd;
use crate::protocol::{Cidr, Command, Reply};

/// A connection to the helper. Each call is one command and waits for its reply.
#[derive(Debug)]
pub struct Helper {
    stream: Mutex<UnixStream>,
}

impl Helper {
    /// Connect to the helper's socket.
    pub fn connect(path: impl AsRef<Path>) -> io::Result<Helper> {
        Ok(Helper::from_stream(UnixStream::connect(path)?))
    }

    /// A helper over an already connected stream (a test's socketpair).
    pub fn from_stream(stream: UnixStream) -> Helper {
        Helper {
            stream: Mutex::new(stream),
        }
    }

    /// Have the helper create the TUN `name` with `mtu`, and return its descriptor.
    pub fn open_tun(&self, name: &str, mtu: u32) -> io::Result<OwnedFd> {
        let command = Command::OpenTun {
            name: name.into(),
            mtu,
        };
        self.raw(&command.encode())?
            .ok_or_else(|| io::Error::other("the helper sent no descriptor"))
    }

    /// Give the TUN `name` an address.
    pub fn add_addr(&self, name: &str, cidr: Cidr) -> io::Result<()> {
        self.simple(Command::Addr {
            name: name.into(),
            cidr,
        })
    }

    pub fn add_route(&self, name: &str, prefix: Cidr) -> io::Result<()> {
        self.simple(Command::RouteAdd {
            name: name.into(),
            prefix,
        })
    }

    pub fn remove_route(&self, name: &str, prefix: Cidr) -> io::Result<()> {
        self.simple(Command::RouteDel {
            name: name.into(),
            prefix,
        })
    }

    /// Remove the routes the helper added for `name` and forget it; the device itself goes when
    /// the descriptor is closed.
    pub fn close(&self, name: &str) -> io::Result<()> {
        self.simple(Command::Close { name: name.into() })
    }

    fn simple(&self, command: Command) -> io::Result<()> {
        self.raw(&command.encode()).map(drop)
    }

    /// Send `line` as it is (newline included) and return the descriptor of the helper's reply,
    /// if it came with one. An `err` reply is an error.
    pub fn raw(&self, line: &str) -> io::Result<Option<OwnedFd>> {
        let stream = self.stream.lock().unwrap_or_else(|e| e.into_inner());
        io::Write::write_all(&mut &*stream, line.as_bytes())?;
        // A descriptor arrives with the first byte of its reply, so read byte by byte.
        let (mut reply, mut fd) = (Vec::new(), None);
        loop {
            let mut byte = [0u8; 1];
            let (n, got) = recv_with_fd(&stream, &mut byte)?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            fd = fd.or(got);
            if byte[0] == b'\n' {
                break;
            }
            reply.push(byte[0]);
            if reply.len() > crate::protocol::MAX_LINE {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "reply too long"));
            }
        }
        let reply = String::from_utf8_lossy(&reply);
        match Reply::parse(&reply).map_err(io::Error::other)? {
            Reply::Ok => Ok(fd),
            Reply::Err(why) => Err(io::Error::other(why)),
        }
    }
}
