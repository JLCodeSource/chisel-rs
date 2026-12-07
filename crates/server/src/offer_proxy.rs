//! The server's SOCKS5 and HTTP proxies into offered networks (decision 0013 §5). An app on
//! the server host connects to one of them for an IP literal inside an offer; the proxy opens
//! a flow to the client that owns it ([`Offers::open`]) and pipes the two. Names are not
//! resolved, and nothing outside the offers is reached.

use std::io;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use chisel_core::log::Logger;
use chisel_core::mappings::Proto;
use chisel_tunnel::Prefixed;
use chisel_tunnel::http_connect::{BAD_REQUEST, MAX_HEAD, Status, parse_connect, respond};
use chisel_tunnel::socks::{self, Target};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;

use crate::log::debug;
use crate::offer_flows::FlowError;
use crate::vpn::Offers;

/// Serve SOCKS5 `CONNECT`s on `listener` until it fails; dropping the future ends every
/// connection.
pub async fn serve_socks(listener: TcpListener, offers: Arc<Offers>, log: Logger) {
    serve(listener, offers, log, |conn, offers| async move {
        socks_session(conn, &offers).await
    })
    .await;
}

/// Serve HTTP `CONNECT`s on `listener` until it fails; dropping the future ends every
/// connection.
pub async fn serve_http(listener: TcpListener, offers: Arc<Offers>, log: Logger) {
    serve(listener, offers, log, |conn, offers| async move {
        http_session(conn, &offers).await
    })
    .await;
}

/// Accept connections and run `session` on each, in a task of its own.
async fn serve<F, Fut>(listener: TcpListener, offers: Arc<Offers>, log: Logger, session: F)
where
    F: Fn(TcpStream, Arc<Offers>) -> Fut,
    Fut: std::future::Future<Output = io::Result<()>> + Send + 'static,
{
    let mut conns = JoinSet::new();
    loop {
        tokio::select! {
            accepted = chisel_tunnel::tcp::accept(&listener) => match accepted {
                Ok(conn) => {
                    let log = log.clone();
                    let served = session(conn, offers.clone());
                    conns.spawn(async move {
                        if let Err(e) = served.await {
                            debug!(log, "vpn: offer proxy: {e}");
                        }
                    });
                }
                Err(e) => {
                    debug!(log, "vpn: offer proxy accept: {e}");
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            },
            Some(_) = conns.join_next() => {}
        }
    }
}

/// An IP literal's destination, or `None` for a name (not resolved, 0013 §5).
fn literal(host: &str, port: u16) -> Option<std::net::SocketAddr> {
    host.parse::<IpAddr>()
        .ok()
        .map(|ip| std::net::SocketAddr::new(ip, port))
}

async fn socks_session(mut conn: TcpStream, offers: &Offers) -> io::Result<()> {
    let dst = match socks::accept(&mut conn).await? {
        Target::Ip(dst) => dst,
        Target::Domain(name, port) => match literal(&name, port) {
            Some(dst) => dst,
            None => {
                socks::reply(&mut conn, socks::ADDRESS_NOT_SUPPORTED, None).await?;
                return Err(io::Error::other(format!("{name}: names are not resolved")));
            }
        },
    };
    let mut flow = match offers.open(dst, Proto::Tcp).await {
        Ok(flow) => flow,
        Err(e) => {
            socks::reply(&mut conn, e.socks_code(), None).await?;
            return Err(failed(dst, &e));
        }
    };
    socks::reply(&mut conn, socks::SUCCESS, None).await?;
    chisel_tunnel::stats::copy_both(&mut conn, &mut flow.stream).await?;
    Ok(())
}

async fn http_session(conn: TcpStream, offers: &Offers) -> io::Result<()> {
    let mut conn = Prefixed::new(conn);
    let head = match conn.read_head(MAX_HEAD).await {
        Ok(head) => head,
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            return respond(&mut conn, BAD_REQUEST).await;
        }
        Err(e) => return Err(e),
    };
    let (host, port) = match parse_connect(&head) {
        Ok(target) => target,
        Err(status) => return respond(&mut conn, status).await,
    };
    let Some(dst) = literal(&host, port) else {
        return respond(&mut conn, BAD_REQUEST).await;
    };
    let mut flow = match offers.open(dst, Proto::Tcp).await {
        Ok(flow) => flow,
        Err(e) => {
            respond(&mut conn, status_of(&e)).await?;
            return Err(failed(dst, &e));
        }
    };
    conn.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
        .await?;
    chisel_tunnel::stats::copy_both(&mut conn, &mut flow.stream).await?;
    Ok(())
}

fn status_of(e: &FlowError) -> Status {
    match e.http_status() {
        403 => Status(403, "Forbidden"),
        503 => Status(503, "Service Unavailable"),
        _ => Status(502, "Bad Gateway"),
    }
}

fn failed(dst: std::net::SocketAddr, e: &FlowError) -> io::Error {
    io::Error::other(format!("CONNECT {dst}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::offer_flows::tests::{offering, sock};
    use chisel_core::log::Logger;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    fn quiet() -> Logger {
        Logger::new("server", false, None)
    }

    /// A proxy on a free port, over offers where `lab` offers `10.8.0.0/16` and `@local` may
    /// reach `allow`; the far end of every flow echoes.
    async fn proxy(
        socks: bool,
        allow: &[&str],
    ) -> (
        std::net::SocketAddr,
        Arc<crate::offer_flows::tests::Fake>,
        impl Drop,
    ) {
        proxy_limited(socks, allow, 8).await
    }

    /// [`proxy`] with at most `max_flows` concurrent flows to the offering client.
    async fn proxy_limited(
        socks: bool,
        allow: &[&str],
        max_flows: usize,
    ) -> (
        std::net::SocketAddr,
        Arc<crate::offer_flows::tests::Fake>,
        impl Drop,
    ) {
        let (offers, fake, attached) = offering(allow, max_flows);
        let offers = Arc::new(offers);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            if socks {
                serve_socks(listener, offers, quiet()).await
            } else {
                serve_http(listener, offers, quiet()).await
            }
        });
        let echo = fake.clone();
        tokio::spawn(async move {
            loop {
                let far = echo.far.lock().unwrap().pop();
                if let Some(mut far) = far {
                    tokio::spawn(async move {
                        let mut buf = [0u8; 64];
                        while let Ok(n) = far.read(&mut buf).await {
                            if n == 0 || far.write_all(&buf[..n]).await.is_err() {
                                break;
                            }
                        }
                    });
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        });
        struct Guard(
            tokio::task::JoinHandle<()>,
            #[allow(dead_code)] crate::offer_flows::Attachment,
        );
        impl Drop for Guard {
            fn drop(&mut self) {
                self.0.abort();
            }
        }
        (addr, fake, Guard(task, attached))
    }

    /// A SOCKS5 `CONNECT` to an IPv4 destination: the reply code, and the stream.
    async fn socks_connect(proxy: std::net::SocketAddr, dst: &str) -> (u8, TcpStream) {
        let dst = sock(dst);
        let mut conn = TcpStream::connect(proxy).await.unwrap();
        conn.write_all(&[5, 1, 0]).await.unwrap();
        let mut method = [0u8; 2];
        conn.read_exact(&mut method).await.unwrap();
        let std::net::IpAddr::V4(ip) = dst.ip() else {
            panic!("v4 only")
        };
        let mut req = vec![5, 1, 0, 1];
        req.extend(ip.octets());
        req.extend(dst.port().to_be_bytes());
        conn.write_all(&req).await.unwrap();
        let mut reply = [0u8; 10];
        conn.read_exact(&mut reply).await.unwrap();
        (reply[1], conn)
    }

    /// 0013 §5: a SOCKS5 `CONNECT` into an offer reaches its owner.
    #[tokio::test]
    async fn socks_connects_into_an_offer() {
        let (addr, fake, _g) = proxy(true, &["@local -> 10.8.0.0/16"]).await;
        let (code, mut conn) = socks_connect(addr, "10.8.0.7:22").await;
        assert_eq!(code, 0);
        conn.write_all(b"hello").await.unwrap();
        let mut got = [0u8; 5];
        conn.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"hello");
        assert_eq!(fake.opened.lock().unwrap().len(), 1);
    }

    /// 0013 §5: outside the offers is network unreachable, no `@local` rule is not allowed,
    /// and a name is an address type the proxy does not serve.
    #[tokio::test]
    async fn socks_answers_each_failure_in_its_own_code() {
        let (addr, fake, _g) = proxy(true, &["@local -> 10.8.0.0/16"]).await;
        assert_eq!(socks_connect(addr, "8.8.8.8:53").await.0, 3);
        let (addr2, _f, _g2) = proxy(true, &[]).await;
        assert_eq!(socks_connect(addr2, "10.8.0.7:22").await.0, 2);
        let mut conn = TcpStream::connect(addr).await.unwrap();
        conn.write_all(&[5, 1, 0]).await.unwrap();
        let mut method = [0u8; 2];
        conn.read_exact(&mut method).await.unwrap();
        let name = b"db.internal";
        let mut req = vec![5, 1, 0, 3, name.len() as u8];
        req.extend(name);
        req.extend(22u16.to_be_bytes());
        conn.write_all(&req).await.unwrap();
        let mut reply = [0u8; 10];
        conn.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply[1], 8);
        assert!(fake.opened.lock().unwrap().is_empty());
    }

    async fn http_connect(proxy: std::net::SocketAddr, target: &str) -> (String, TcpStream) {
        let mut conn = TcpStream::connect(proxy).await.unwrap();
        conn.write_all(format!("CONNECT {target} HTTP/1.1\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            conn.read_exact(&mut b).await.unwrap();
            head.push(b[0]);
        }
        let status = String::from_utf8(head)
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .to_owned();
        (status, conn)
    }

    /// 0013 §5: an HTTP `CONNECT` into an offer reaches its owner, and each failure is its
    /// status: a name 400, outside the offers 502, no `@local` rule 403.
    #[tokio::test]
    async fn http_connects_into_an_offer_and_answers_failures_by_status() {
        let (addr, _fake, _g) = proxy(false, &["@local -> 10.8.0.0/16"]).await;
        let (status, mut conn) = http_connect(addr, "10.8.0.7:22").await;
        assert_eq!(status, "HTTP/1.1 200 Connection established");
        conn.write_all(b"hello").await.unwrap();
        let mut got = [0u8; 5];
        conn.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"hello");
        assert_eq!(
            http_connect(addr, "8.8.8.8:53").await.0,
            "HTTP/1.1 502 Bad Gateway"
        );
        assert_eq!(
            http_connect(addr, "db.internal:22").await.0,
            "HTTP/1.1 400 Bad Request"
        );
        let (addr2, _f, _g2) = proxy(false, &[]).await;
        assert_eq!(
            http_connect(addr2, "10.8.0.7:22").await.0,
            "HTTP/1.1 403 Forbidden"
        );
    }

    /// A SOCKS5 `UDP ASSOCIATE`: the TCP connection that holds it open, and the relay's
    /// address, from the reply.
    async fn associate(proxy: std::net::SocketAddr) -> (TcpStream, std::net::SocketAddr) {
        let mut conn = TcpStream::connect(proxy).await.unwrap();
        conn.write_all(&[5, 1, 0]).await.unwrap();
        let mut method = [0u8; 2];
        conn.read_exact(&mut method).await.unwrap();
        conn.write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0])
            .await
            .unwrap();
        let mut reply = [0u8; 10];
        conn.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply[1], 0, "UDP ASSOCIATE refused: {reply:?}");
        let port = u16::from_be_bytes([reply[8], reply[9]]);
        (conn, std::net::SocketAddr::from(([127, 0, 0, 1], port)))
    }

    /// A SOCKS5 UDP datagram to the IPv4 `dst`.
    fn udp_packet(dst: &str, payload: &[u8]) -> Vec<u8> {
        let dst = sock(dst);
        let std::net::IpAddr::V4(ip) = dst.ip() else {
            panic!("v4 only")
        };
        let mut packet = vec![0, 0, 0, 1];
        packet.extend(ip.octets());
        packet.extend(dst.port().to_be_bytes());
        packet.extend(payload);
        packet
    }

    /// 0013 §5: a SOCKS5 `UDP ASSOCIATE` relays datagrams into an offer, through a
    /// `vpn-udp@D` flow to its owner, and each reply comes back naming its source.
    #[tokio::test]
    async fn socks_udp_associate_relays_datagrams_into_an_offer() {
        let (addr, fake, _g) = proxy(true, &["@local -> 10.8.0.0/16"]).await;
        let (_hold, relay) = associate(addr).await;
        let app = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        app.send_to(&udp_packet("10.8.0.7:5353", b"hello"), relay)
            .await
            .unwrap();
        let mut buf = [0u8; 128];
        let (n, _) = tokio::time::timeout(Duration::from_secs(5), app.recv_from(&mut buf))
            .await
            .expect("a reply")
            .unwrap();
        assert_eq!(&buf[..n], &udp_packet("10.8.0.7:5353", b"hello")[..]);
        assert_eq!(
            *fake.opened.lock().unwrap(),
            [(Proto::Udp, sock("10.8.0.7:5353"))]
        );
    }

    /// 0013 §5, §8: the proxy is for offered networks only and never becomes a way out through
    /// the server's own network: a datagram to an address in no offer, to a reserved prefix, to
    /// a name, or without an `@local` rule is dropped, opens no flow, and reaches no socket on
    /// the server's side.
    #[tokio::test]
    async fn socks_udp_never_falls_back_to_the_servers_own_network() {
        let local = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let local_addr = local.local_addr().unwrap();
        let (addr, fake, _g) = proxy(true, &["@local -> 10.8.0.0/16"]).await;
        let (_hold, relay) = associate(addr).await;
        let app = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        // In no offer, but a real socket on this machine would take it.
        app.send_to(&udp_packet(&local_addr.to_string(), b"out"), relay)
            .await
            .unwrap();
        app.send_to(&udp_packet("8.8.8.8:53", b"out"), relay)
            .await
            .unwrap();
        // A name: not resolved.
        let mut named = vec![0, 0, 0, 3, 11];
        named.extend(b"db.internal");
        named.extend(53u16.to_be_bytes());
        named.extend(b"out");
        app.send_to(&named, relay).await.unwrap();
        let mut buf = [0u8; 64];
        let silent = |r: Result<_, _>| r.is_err();
        assert!(silent(
            tokio::time::timeout(Duration::from_millis(300), local.recv_from(&mut buf)).await
        ));
        assert!(silent(
            tokio::time::timeout(Duration::from_millis(100), app.recv_from(&mut buf)).await
        ));
        assert!(fake.opened.lock().unwrap().is_empty());
        // No `@local` rule: an offer's own address is refused as well.
        let (addr2, fake2, _g2) = proxy(true, &[]).await;
        let (_hold2, relay2) = associate(addr2).await;
        app.send_to(&udp_packet("10.8.0.7:5353", b"no"), relay2)
            .await
            .unwrap();
        assert!(silent(
            tokio::time::timeout(Duration::from_millis(300), app.recv_from(&mut buf)).await
        ));
        assert!(fake2.opened.lock().unwrap().is_empty());
    }

    /// 0013 §5: the per-client flow limit holds for an association's flows: beyond it a
    /// datagram is dropped, not queued.
    #[tokio::test]
    async fn socks_udp_flows_count_against_the_clients_flow_limit() {
        let (addr, fake, _g) = proxy_limited(true, &["@local -> 10.8.0.0/16"], 1).await;
        let (_hold, relay) = associate(addr).await;
        let app = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        app.send_to(&udp_packet("10.8.0.7:1", b"one"), relay)
            .await
            .unwrap();
        let mut buf = [0u8; 64];
        tokio::time::timeout(Duration::from_secs(5), app.recv_from(&mut buf))
            .await
            .expect("the first flow answers")
            .unwrap();
        app.send_to(&udp_packet("10.8.0.8:2", b"two"), relay)
            .await
            .unwrap();
        let second =
            tokio::time::timeout(Duration::from_millis(300), app.recv_from(&mut buf)).await;
        assert!(second.is_err(), "a second flow opened beyond the limit");
        assert_eq!(fake.opened.lock().unwrap().len(), 1);
    }
}
