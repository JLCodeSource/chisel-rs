//! [`Prefixed`]: an HTTP head read in chunks, with the bytes after it kept for the stream.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf};

/// A connection with the bytes read past an HTTP head (if any) replayed before the socket's
/// own: the server reads the client's request head through it, the client the server's 101.
pub struct Prefixed<S> {
    inner: S,
    /// Bytes read but not yet handed out; `buf[pos..]` is still to come.
    buf: Vec<u8>,
    pos: usize,
}

/// How much the head reader asks the socket for at a time.
const HEAD_CHUNK: usize = 4096;

impl<S: AsyncRead + Unpin> Prefixed<S> {
    /// Wraps `inner`, with nothing read yet.
    pub fn new(inner: S) -> Self {
        Self::with_prefix(Vec::new(), inner)
    }

    /// Wraps `inner`, handing out `prefix` before anything `inner` sends.
    pub fn with_prefix(prefix: Vec<u8>, inner: S) -> Self {
        Prefixed {
            inner,
            buf: prefix,
            pos: 0,
        }
    }

    /// The wrapped stream.
    pub fn get_ref(&self) -> &S {
        &self.inner
    }

    /// The bytes read past the head and not yet handed out.
    pub fn buffer(&self) -> &[u8] {
        &self.buf[self.pos..]
    }

    /// Reads an HTTP head, up to and including the blank line, in chunks rather than a read
    /// (a syscall) per byte. Whatever came in after the head (a body, the first websocket
    /// frames) is kept and read back first.
    pub async fn read_head(&mut self, max: usize) -> io::Result<Vec<u8>> {
        let mut scanned = 0;
        loop {
            if let Some(at) = self.buf[scanned..]
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
            {
                let end = scanned + at + 4;
                if end > max {
                    break;
                }
                let rest = self.buf.split_off(end);
                return Ok(std::mem::replace(&mut self.buf, rest));
            }
            if self.buf.len() >= max {
                break;
            }
            scanned = self.buf.len().saturating_sub(3);
            self.buf.reserve(HEAD_CHUNK);
            if self.inner.read_buf(&mut self.buf).await? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "HTTP head too large",
        ))
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Prefixed<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = &mut *self;
        if this.pos < this.buf.len() {
            let n = buf.remaining().min(this.buf.len() - this.pos);
            buf.put_slice(&this.buf[this.pos..this.pos + n]);
            this.pos += n;
            if this.pos == this.buf.len() {
                this.buf = Vec::new();
                this.pos = 0;
            }
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut this.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Prefixed<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
