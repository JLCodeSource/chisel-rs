//! File descriptors over a Unix socket (`SCM_RIGHTS`): how the helper hands the TUN over.

use std::io;
use std::os::fd::{OwnedFd, RawFd};
use std::os::unix::net::UnixStream;

/// Send `data` and, with it, a duplicate of `fd`.
pub fn send_with_fd(socket: &UnixStream, data: &[u8], fd: RawFd) -> io::Result<()> {
    todo!("{socket:?} {data:?} {fd}")
}

/// Receive up to `buf.len()` bytes and the descriptor that came with them, if any.
pub fn recv_with_fd(socket: &UnixStream, buf: &mut [u8]) -> io::Result<(usize, Option<OwnedFd>)> {
    todo!("{socket:?} {}", buf.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};

    #[test]
    fn a_descriptor_crosses_a_socketpair_with_its_message() {
        let (a, b) = UnixStream::pair().unwrap();
        let (mut keep, give) = UnixStream::pair().unwrap();
        send_with_fd(&a, b"ok\n", give.as_raw_fd()).unwrap();
        drop(give);
        let mut buf = [0u8; 16];
        let (n, fd) = recv_with_fd(&b, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"ok\n");
        let mut received = unsafe { UnixStream::from_raw_fd(fd.expect("a descriptor").into_raw_fd()) };
        // The received descriptor is the other end of `keep`: what one writes the other reads.
        received.write_all(b"through").unwrap();
        let mut got = [0u8; 7];
        keep.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"through");
    }

    #[test]
    fn a_message_without_a_descriptor_has_none() {
        let (a, b) = UnixStream::pair().unwrap();
        (&a).write_all(b"err no\n").unwrap();
        let mut buf = [0u8; 16];
        let (n, fd) = recv_with_fd(&b, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"err no\n");
        assert!(fd.is_none());
    }
}
