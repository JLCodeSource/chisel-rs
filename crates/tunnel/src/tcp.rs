//! TCP sockets for the tunnel. Go's `net` package turns on `TCP_NODELAY` for every TCP
//! connection it dials or accepts; Rust's do not, so Nagle plus delayed ACK stalls small
//! writes (~40 ms per transfer). Every socket the port creates goes through here.

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream, ToSocketAddrs};

/// Dial `addr`.
pub async fn connect(addr: impl ToSocketAddrs) -> io::Result<TcpStream> {
    tuned(TcpStream::connect(addr).await?)
}

/// Dial `addr`, giving up after `timeout` with an `io::ErrorKind::TimedOut` error, which
/// [`dial_error_text`] renders as Go's `dial tcp …: i/o timeout` (`net.Dialer{Timeout}`).
pub async fn connect_within(
    addr: impl ToSocketAddrs,
    timeout: std::time::Duration,
) -> io::Result<TcpStream> {
    tokio::time::timeout(timeout, connect(addr))
        .await
        .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
}

/// Accept the next connection on `listener`.
pub async fn accept(listener: &TcpListener) -> io::Result<TcpStream> {
    tuned(listener.accept().await?.0)
}

fn tuned(stream: TcpStream) -> io::Result<TcpStream> {
    stream.set_nodelay(true)?;
    Ok(stream)
}

/// The channel-open rejection Go's exit side sends when the target dial fails:
/// `ssh.ConnectionFailed` carrying `err.Error()` of `net.Dialer` (`tunnel_out_ssh.go:69-75`).
pub fn connect_failed(dest: &str, err: &io::Error) -> russh::ChannelOpenFailure {
    russh::ChannelOpenFailure::Other {
        code: 2,
        reason: dial_error_text(dest, err),
    }
}

/// Go's `net.Dialer` error text for a failed dial of `dest`: a tunnel's channel reject reason
/// and the server's `--backend` proxy error.
pub fn dial_error_text(dest: &str, err: &io::Error) -> String {
    let text = err.to_string();
    // A host that does not resolve: Go's `*net.DNSError` ("no such host" for NXDOMAIN).
    if let Some(reason) = text.strip_prefix("failed to lookup address information: ") {
        let host = dest.rsplit_once(':').map_or(dest, |(host, _)| host);
        let host = host.trim_matches(['[', ']']);
        let reason = match reason {
            "Name or service not known" | "nodename nor servname provided, or not known" => {
                "no such host".to_owned()
            }
            other => other.to_lowercase(),
        };
        return format!("dial tcp: lookup {host}: {reason}");
    }
    match err.kind() {
        io::ErrorKind::TimedOut => format!("dial tcp {dest}: i/o timeout"),
        _ => format!("dial tcp {dest}: {}", os_error_text(Syscall::Connect, err)),
    }
}

/// Go's `*net.OpError` text for a failed read on the connection from `local` to `peer`.
pub fn read_error_text(local: SocketAddr, peer: SocketAddr, err: &io::Error) -> String {
    op_error_text(Syscall::Read, local, peer, err)
}

/// Go's `*net.OpError` text for a `call` that failed with `err` on the connection from
/// `local` to `peer`: `<op> tcp <local>-><peer>: <syscall>: <errno>`.
fn op_error_text(call: Syscall, local: SocketAddr, peer: SocketAddr, err: &io::Error) -> String {
    let op = call.op();
    format!("{op} tcp {local}->{peer}: {}", os_error_text(call, err))
}

/// The syscall a Go `*net.OpError` names before the OS error text.
#[derive(Clone, Copy, Debug)]
enum Syscall {
    Connect,
    Read,
    Write,
}

/// Go's `*net.OpError` for a read or write that failed with an OS error on the TCP connection
/// from `local` to `peer`: `read tcp <local>-><peer>: read: connection reset by peer` (on
/// Windows `wsarecv: ...`), or the same for `write`. [`OpErrors`] puts one inside the
/// `io::Error` of the failed call, so a layer above (TLS, WebSocket, SSH) can word it as Go.
#[derive(Debug)]
pub struct OpError {
    call: Syscall,
    local: SocketAddr,
    peer: SocketAddr,
    source: io::Error,
}

impl std::fmt::Display for OpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = op_error_text(self.call, self.local, self.peer, &self.source);
        f.write_str(&text)
    }
}

impl std::error::Error for OpError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

/// A connection whose OS read and write errors carry an [`OpError`] naming the call and
/// both ends, as Go's `net.Conn` errors do; its other errors pass through untouched.
pub struct OpErrors<S> {
    inner: S,
    local: SocketAddr,
    peer: SocketAddr,
}

impl<S> OpErrors<S> {
    /// Wraps `inner`, the connection from `local` to `peer`.
    pub fn new(inner: S, local: SocketAddr, peer: SocketAddr) -> Self {
        OpErrors { inner, local, peer }
    }

    fn tag(&self, call: Syscall, err: io::Error) -> io::Error {
        if err.raw_os_error().is_none() {
            return err;
        }
        let kind = err.kind();
        let (local, peer) = (self.local, self.peer);
        io::Error::new(
            kind,
            OpError {
                call,
                local,
                peer,
                source: err,
            },
        )
    }
}

impl OpErrors<TcpStream> {
    /// Wraps a connected TCP stream, naming its own two ends.
    pub fn over(tcp: TcpStream) -> io::Result<Self> {
        let (local, peer) = (tcp.local_addr()?, tcp.peer_addr()?);
        Ok(OpErrors::new(tcp, local, peer))
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for OpErrors<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match Pin::new(&mut self.inner).poll_read(cx, buf) {
            Poll::Ready(Err(e)) => Poll::Ready(Err(self.tag(Syscall::Read, e))),
            other => other,
        }
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for OpErrors<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        match Pin::new(&mut self.inner).poll_write(cx, data) {
            Poll::Ready(Err(e)) => Poll::Ready(Err(self.tag(Syscall::Write, e))),
            other => other,
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match Pin::new(&mut self.inner).poll_flush(cx) {
            Poll::Ready(Err(e)) => Poll::Ready(Err(self.tag(Syscall::Write, e))),
            other => other,
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// `call` failing with `err`, as Go's `os.SyscallError` prints it on this platform.
/// Errors that did not come from the OS (no errno) read the POSIX way.
fn os_error_text(call: Syscall, err: &io::Error) -> String {
    let windows = cfg!(windows) && err.raw_os_error().is_some();
    syscall_error_text(call, &chisel_core::errno::os_message(err), windows)
}

/// `call` failing with the OS's `message`: POSIX Go names the syscall and lower-cases the
/// errno text; Windows Go names the Winsock call and keeps `FormatMessage`'s text as is.
fn syscall_error_text(call: Syscall, message: &str, windows: bool) -> String {
    let text = chisel_core::errno::go_case(message, true, windows);
    format!("{}: {text}", call.name(windows))
}

impl Syscall {
    /// The `Op` of Go's `*net.OpError` for the call: the `net.Conn` method that made it.
    fn op(self) -> &'static str {
        match self {
            Syscall::Connect => "dial",
            Syscall::Read => "read",
            Syscall::Write => "write",
        }
    }

    /// The call's name in Go's error text on POSIX or on Windows.
    fn name(self, windows: bool) -> &'static str {
        match (self, windows) {
            (Syscall::Connect, false) => "connect",
            (Syscall::Read, false) => "read",
            (Syscall::Write, false) => "write",
            (Syscall::Connect, true) => "connectex",
            (Syscall::Read, true) => "wsarecv",
            (Syscall::Write, true) => "wsasend",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A failed write names Go's write call: POSIX `write`, Windows `wsasend`.
    #[test]
    fn write_errors_name_gos_call_on_each_platform() {
        let reset = "An existing connection was forcibly closed by the remote host.";
        assert_eq!(
            syscall_error_text(Syscall::Write, "Broken pipe", false),
            "write: broken pipe"
        );
        assert_eq!(
            syscall_error_text(Syscall::Write, reset, true),
            format!("wsasend: {reset}")
        );
    }

    /// A stream whose every read and write fails with `code` (an OS error), or with a
    /// non-OS error when `code` is `None`.
    struct Failing(Option<i32>);

    impl Failing {
        fn err(&self) -> io::Error {
            match self.0 {
                Some(code) => io::Error::from_raw_os_error(code),
                None => io::Error::other("not from the OS"),
            }
        }
    }

    impl AsyncRead for Failing {
        fn poll_read(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            Poll::Ready(Err(self.err()))
        }
    }

    impl AsyncWrite for Failing {
        fn poll_write(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &[u8],
        ) -> Poll<io::Result<usize>> {
            Poll::Ready(Err(self.err()))
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    /// An OS error from a read or a write on the wrapped stream reads like Go's
    /// `*net.OpError` for that call, naming both ends; its kind is kept, and errors that
    /// did not come from the OS pass through untouched.
    #[tokio::test]
    async fn stream_errors_carry_the_call_and_both_ends() {
        let local: SocketAddr = "127.0.0.1:50000".parse().unwrap();
        let peer: SocketAddr = "127.0.0.1:8080".parse().unwrap();
        let os = io::Error::from_raw_os_error(104);
        let mut stream = OpErrors::new(Failing(Some(104)), local, peer);

        let read = stream.read(&mut [0; 8]).await.unwrap_err();
        assert_eq!(read.kind(), os.kind());
        assert_eq!(
            read.get_ref().unwrap().to_string(),
            format!(
                "read tcp {local}->{peer}: {}",
                os_error_text(Syscall::Read, &os)
            )
        );
        let write = stream.write(b"x").await.unwrap_err();
        assert_eq!(
            write.get_ref().unwrap().to_string(),
            format!(
                "write tcp {local}->{peer}: {}",
                os_error_text(Syscall::Write, &os)
            )
        );

        let mut plain = OpErrors::new(Failing(None), local, peer);
        let err = plain.read(&mut [0; 8]).await.unwrap_err();
        assert_eq!(err.to_string(), "not from the OS");
        assert!(err.get_ref().unwrap().downcast_ref::<OpError>().is_none());
    }

    /// Go's `*net.OpError` names the syscall before the OS text, and the names and wording
    /// are the platform's: POSIX `connect`/`read` with the errno's lower-case text, Windows
    /// `connectex`/`wsarecv` with `FormatMessage`'s own text, capitals and full stop kept.
    /// Checked for both platforms on every OS, since only one of them runs each lane.
    #[test]
    fn syscall_errors_read_like_gos_on_each_platform() {
        let refused = "No connection could be made because the target machine actively refused it.";
        let reset = "An existing connection was forcibly closed by the remote host.";
        let cases = [
            (
                Syscall::Connect,
                "Connection refused",
                false,
                "connect: connection refused",
            ),
            (
                Syscall::Read,
                "Connection reset by peer",
                false,
                "read: connection reset by peer",
            ),
            (
                Syscall::Connect,
                refused,
                true,
                &format!("connectex: {refused}"),
            ),
            (Syscall::Read, reset, true, &format!("wsarecv: {reset}")),
        ];
        for (call, message, windows, want) in cases {
            assert_eq!(syscall_error_text(call, message, windows), want);
        }
    }

    /// Go's `net.Dialer` error texts, which Go sends as the channel reject reason.
    #[test]
    fn dial_failures_read_like_gos_net_errors() {
        let refused = io::Error::from(io::ErrorKind::ConnectionRefused);
        assert_eq!(
            dial_error_text("127.0.0.1:1", &refused),
            "dial tcp 127.0.0.1:1: connect: connection refused"
        );
        let timed_out = io::Error::from(io::ErrorKind::TimedOut);
        assert_eq!(
            dial_error_text("10.0.0.1:81", &timed_out),
            "dial tcp 10.0.0.1:81: i/o timeout"
        );
        // An unknown host fails in the lookup, before any connect: Go's `*net.DNSError`.
        for unknown in [
            "failed to lookup address information: Name or service not known",
            "failed to lookup address information: nodename nor servname provided, or not known",
        ] {
            assert_eq!(
                dial_error_text("nohost.invalid:80", &io::Error::other(unknown)),
                "dial tcp: lookup nohost.invalid: no such host"
            );
        }
    }
}
