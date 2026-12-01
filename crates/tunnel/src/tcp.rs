//! TCP sockets for the tunnel. Go's `net` package turns on `TCP_NODELAY` for every TCP
//! connection it dials or accepts; Rust's do not, so Nagle plus delayed ACK stalls small
//! writes (~40 ms per transfer). Every socket the port creates goes through here.

use std::io;

use tokio::net::{TcpListener, TcpStream, ToSocketAddrs};

/// Dial `addr`.
pub async fn connect(addr: impl ToSocketAddrs) -> io::Result<TcpStream> {
    tuned(TcpStream::connect(addr).await?)
}

/// Accept the next connection on `listener`.
pub async fn accept(listener: &TcpListener) -> io::Result<TcpStream> {
    tuned(listener.accept().await?.0)
}

fn tuned(stream: TcpStream) -> io::Result<TcpStream> {
    stream.set_nodelay(true)?;
    Ok(stream)
}
