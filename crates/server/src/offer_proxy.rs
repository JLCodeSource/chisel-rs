//! The server's SOCKS5 and HTTP proxies into offered networks (decision 0013 §5). An app on
//! the server host connects to one of them for an IP literal inside an offer; the proxy opens
//! a flow to the client that owns it ([`Offers::open`]) and pipes the two. Names are not
//! resolved, and nothing outside the offers is reached.

use std::sync::Arc;

use chisel_core::log::Logger;
use tokio::net::TcpListener;

use crate::vpn::Offers;

/// Serve SOCKS5 `CONNECT`s on `listener` until it fails; dropping the future ends every
/// connection.
pub async fn serve_socks(listener: TcpListener, offers: Arc<Offers>, log: Logger) {
    let _ = (listener, offers, log);
    todo!()
}

/// Serve HTTP `CONNECT`s on `listener` until it fails; dropping the future ends every
/// connection.
pub async fn serve_http(listener: TcpListener, offers: Arc<Offers>, log: Logger) {
    let _ = (listener, offers, log);
    todo!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::offer_flows::tests::{offering, sock};
    use chisel_core::log::Logger;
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
        let (offers, fake, attached) = offering(allow, 8);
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
        struct Guard(tokio::task::JoinHandle<()>, crate::offer_flows::Attachment);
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
}
