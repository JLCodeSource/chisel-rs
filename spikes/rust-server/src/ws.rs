//! Adapter: WebSocket (binary messages) <-> AsyncRead/AsyncWrite, as chisel's cnet.wsConn does.
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use futures_util::{Sink, Stream};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

pub const PROTOCOL: &str = "chisel-v3";

pub struct WsConn {
    inner: WebSocketStream<TcpStream>,
    buf: Vec<u8>,
    pos: usize,
}

#[allow(clippy::result_large_err)] // tungstenite callback signature fixes the Err type
pub async fn accept(tcp: TcpStream) -> anyhow::Result<WsConn> {
    let cb = |req: &Request, mut resp: Response| -> Result<Response, ErrorResponse> {
        let ok = req
            .headers()
            .get("Sec-WebSocket-Protocol")
            .is_some_and(|v| v.as_bytes() == PROTOCOL.as_bytes());
        if !ok {
            return Err(ErrorResponse::new(Some("Not found".into())));
        }
        resp.headers_mut()
            .insert("Sec-WebSocket-Protocol", HeaderValue::from_static(PROTOCOL));
        Ok(resp)
    };
    let inner = tokio_tungstenite::accept_hdr_async(tcp, cb).await?;
    Ok(WsConn {
        inner,
        buf: Vec::new(),
        pos: 0,
    })
}

fn err(e: impl std::error::Error + Send + Sync + 'static) -> io::Error {
    io::Error::other(e)
}

impl AsyncRead for WsConn {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        out: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            if self.pos < self.buf.len() {
                let n = (self.buf.len() - self.pos).min(out.remaining());
                out.put_slice(&self.buf[self.pos..self.pos + n]);
                self.pos += n;
                return Poll::Ready(Ok(()));
            }
            match Pin::new(&mut self.inner).poll_next(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(None) => return Poll::Ready(Ok(())),
                Poll::Ready(Some(Err(e))) => return Poll::Ready(Err(err(e))),
                Poll::Ready(Some(Ok(Message::Binary(b)))) => {
                    self.buf = b.to_vec();
                    self.pos = 0;
                }
                Poll::Ready(Some(Ok(Message::Close(_)))) => return Poll::Ready(Ok(())),
                Poll::Ready(Some(Ok(_))) => {}
            }
        }
    }
}

impl AsyncWrite for WsConn {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        match Pin::new(&mut self.inner).poll_ready(cx) {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(Err(e)) => return Poll::Ready(Err(err(e))),
            Poll::Ready(Ok(())) => {}
        }
        Pin::new(&mut self.inner)
            .start_send(Message::Binary(data.to_vec().into()))
            .map_err(err)?;
        Poll::Ready(Ok(data.len()))
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx).map_err(err)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_close(cx).map_err(err)
    }
}
