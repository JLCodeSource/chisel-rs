//! A minimal SOCKS5 server for chisel's `socks` channels: no authentication, TCP `CONNECT`
//! only, replies as `armon/go-socks5` (the library Go chisel embeds) sends them.
//! `UDP ASSOCIATE` is not served here (it answers "command not supported", as go-socks5
//! does).

use std::io;
use std::net::{IpAddr, SocketAddr};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// The `chisel` channel destination that asks the far side for its SOCKS5 server.
pub const DESTINATION: &str = "socks";

const VERSION: u8 = 5;
const CMD_CONNECT: u8 = 1;

/// Reply codes (RFC 1928 §6).
pub const SUCCESS: u8 = 0;
pub const GENERAL_FAILURE: u8 = 1;
pub const NOT_ALLOWED: u8 = 2;
pub const NETWORK_UNREACHABLE: u8 = 3;
pub const HOST_UNREACHABLE: u8 = 4;
pub const CONNECTION_REFUSED: u8 = 5;
pub const COMMAND_NOT_SUPPORTED: u8 = 7;
pub const ADDRESS_NOT_SUPPORTED: u8 = 8;

const NO_AUTH: u8 = 0;
const NO_ACCEPTABLE_METHOD: u8 = 0xff;

/// Where a request wants to connect.
#[derive(Debug, PartialEq, Eq)]
pub enum Target {
    Ip(SocketAddr),
    Domain(String, u16),
}

/// Serve one SOCKS5 session over `stream` (the SSH channel), then return.
pub async fn serve<S>(mut stream: S) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let target = accept(&mut stream).await?;
    let dialed = match &target {
        Target::Ip(addr) => crate::tcp::connect(addr).await,
        Target::Domain(host, port) => crate::tcp::connect((host.as_str(), *port)).await,
    };
    let mut upstream = match dialed {
        Ok(conn) => conn,
        Err(e) => {
            reply(&mut stream, failure_code(&e), None).await?;
            return Err(e);
        }
    };
    reply(&mut stream, SUCCESS, upstream.local_addr().ok()).await?;
    crate::stats::copy_both(&mut stream, &mut upstream).await?;
    Ok(())
}

/// Read a SOCKS5 session's method negotiation and its `CONNECT` request, and return the
/// target, for the caller to connect to and [`reply`]. An address type or a command that is
/// not served is answered here, and is an error.
pub async fn accept<S>(stream: &mut S) -> io::Result<Target>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    negotiate(stream).await?;
    let mut head = [0u8; 3];
    stream.read_exact(&mut head).await?;
    if head[0] != VERSION {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "bad version"));
    }
    let target = match read_target(stream).await {
        Ok(target) => target,
        Err(e) if e.kind() == io::ErrorKind::Unsupported => {
            reply(stream, ADDRESS_NOT_SUPPORTED, None).await?;
            return Err(e);
        }
        Err(e) => return Err(e),
    };
    if head[1] != CMD_CONNECT {
        reply(stream, COMMAND_NOT_SUPPORTED, None).await?;
        return Err(io::Error::other(format!("unsupported command {}", head[1])));
    }
    Ok(target)
}

/// The method negotiation: accept "no authentication" if the client offers it.
async fn negotiate<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut S) -> io::Result<()> {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).await?;
    if head[0] != VERSION {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "bad version"));
    }
    let mut methods = vec![0u8; usize::from(head[1])];
    stream.read_exact(&mut methods).await?;
    if methods.contains(&NO_AUTH) {
        stream.write_all(&[VERSION, NO_AUTH]).await
    } else {
        stream.write_all(&[VERSION, NO_ACCEPTABLE_METHOD]).await?;
        Err(io::Error::other("no supported authentication method"))
    }
}

async fn read_target<S: AsyncRead + Unpin>(stream: &mut S) -> io::Result<Target> {
    let host = match stream.read_u8().await? {
        1 => IpAddr::from(stream.read_u32().await?.to_be_bytes()),
        4 => {
            let mut ip = [0u8; 16];
            stream.read_exact(&mut ip).await?;
            IpAddr::from(ip)
        }
        3 => {
            let mut name = vec![0u8; usize::from(stream.read_u8().await?)];
            stream.read_exact(&mut name).await?;
            let port = stream.read_u16().await?;
            return Ok(Target::Domain(
                String::from_utf8_lossy(&name).into_owned(),
                port,
            ));
        }
        _ => return Err(io::Error::new(io::ErrorKind::Unsupported, "address type")),
    };
    Ok(Target::Ip(SocketAddr::new(host, stream.read_u16().await?)))
}

/// go-socks5 maps by error text: refused, network unreachable, else host unreachable.
fn failure_code(e: &io::Error) -> u8 {
    match e.kind() {
        io::ErrorKind::ConnectionRefused => CONNECTION_REFUSED,
        io::ErrorKind::NetworkUnreachable => NETWORK_UNREACHABLE,
        _ => HOST_UNREACHABLE,
    }
}

/// `VER REP RSV ATYP BND.ADDR BND.PORT`; no address is sent as IPv4 0.0.0.0:0.
pub async fn reply<S: AsyncWrite + Unpin>(
    stream: &mut S,
    code: u8,
    bound: Option<SocketAddr>,
) -> io::Result<()> {
    let mut out = vec![VERSION, code, 0];
    match bound {
        Some(SocketAddr::V4(a)) => {
            out.push(1);
            out.extend(a.ip().octets());
            out.extend(a.port().to_be_bytes());
        }
        Some(SocketAddr::V6(a)) => {
            out.push(4);
            out.extend(a.ip().octets());
            out.extend(a.port().to_be_bytes());
        }
        None => out.extend([1, 0, 0, 0, 0, 0, 0]),
    }
    stream.write_all(&out).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    /// Drive `serve` over an in-memory pipe from the client side.
    async fn session(request: &[u8]) -> (Vec<u8>, io::Result<()>) {
        let (mut client, server) = tokio::io::duplex(1024);
        let task = tokio::spawn(serve(server));
        client.write_all(request).await.unwrap();
        client.shutdown().await.unwrap();
        let mut out = Vec::new();
        client.read_to_end(&mut out).await.unwrap();
        (out, task.await.unwrap())
    }

    #[tokio::test]
    async fn refuses_clients_without_the_no_auth_method() {
        let (out, result) = session(&[5, 1, 2]).await;
        assert_eq!(out, [5, 0xff]);
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn udp_associate_is_not_supported() {
        let (out, _) = session(&[5, 1, 0, 5, 3, 0, 1, 127, 0, 0, 1, 0, 53]).await;
        assert_eq!(out, [5, 0, 5, 7, 0, 1, 0, 0, 0, 0, 0, 0]);
    }

    /// go-socks5 proxies each direction on its own and `CloseWrite`s the far side, so a target
    /// that answers only after EOF still gets its reply to the client.
    #[tokio::test]
    async fn half_close_still_delivers_the_reply() {
        let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = target.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut conn, _) = target.accept().await.unwrap();
            let mut got = Vec::new();
            conn.read_to_end(&mut got).await.unwrap();
            got.push(b'!');
            conn.write_all(&got).await.unwrap();
        });
        let mut req = vec![5, 1, 0, 5, 1, 0, 1, 127, 0, 0, 1];
        req.extend(port.to_be_bytes());
        req.extend(b"hello");
        let (out, _) = session(&req).await;
        assert_eq!(&out[..2], [5, 0]);
        assert_eq!(&out[2..12], [5, 0, 0, 1, 127, 0, 0, 1, out[10], out[11]]);
        assert_eq!(&out[12..], b"hello!");
    }

    #[tokio::test]
    async fn unknown_address_type_is_reported() {
        let (out, _) = session(&[5, 1, 0, 5, 1, 0, 9]).await;
        assert_eq!(out, [5, 0, 5, 8, 0, 1, 0, 0, 0, 0, 0, 0]);
    }

    #[tokio::test]
    async fn connect_to_a_closed_port_is_refused() {
        let port = {
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            l.local_addr().unwrap().port()
        };
        let mut req = vec![5, 1, 0, 5, 1, 0, 1, 127, 0, 0, 1];
        req.extend(port.to_be_bytes());
        let (out, _) = session(&req).await;
        assert_eq!(out, [5, 0, 5, 5, 0, 1, 0, 0, 0, 0, 0, 0]);
    }
}
