//! `--proxy`: reach the chisel server through an HTTP CONNECT or SOCKS5 proxy
//! (Go `client.setProxy`, `client/client.go`).

use std::io;
use std::net::IpAddr;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

/// A parsed `--proxy` URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proxy {
    /// The URL as given, for the "Connecting to ... via <proxy>" log line.
    pub raw: String,
    scheme: String,
    /// `host:port` of the proxy itself.
    host_port: String,
    credentials: Option<(String, String)>,
}

impl Proxy {
    /// Mirrors Go's `url.Parse` failure for the proxy flag: `Invalid proxy URL (<reason>)`.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let invalid = |why: String| format!("Invalid proxy URL (parse {raw:?}: {why})");
        let (scheme, rest) = raw
            .split_once("://")
            .ok_or_else(|| invalid("missing protocol scheme".into()))?;
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..end];
        let (userinfo, host_port) = match authority.rsplit_once('@') {
            Some((u, h)) => (Some(u), h),
            None => (None, authority),
        };
        let credentials = userinfo
            .map(|u| {
                let (user, pass) = u.split_once(':').unwrap_or((u, ""));
                Ok((percent_decode(user)?, percent_decode(pass)?))
            })
            .transpose()
            .map_err(invalid)?;
        percent_decode(host_port).map_err(invalid)?;
        Ok(Proxy {
            raw: raw.to_string(),
            scheme: scheme.to_ascii_lowercase(),
            host_port: host_port.to_string(),
            credentials,
        })
    }

    /// Opens a TCP stream to `target` (`host:port`): straight there without a proxy.
    pub async fn dial(proxy: Option<&Proxy>, target: &str) -> io::Result<TcpStream> {
        let Some(p) = proxy else {
            return connect_nodelay(target).await;
        };
        if p.scheme.starts_with("socks") {
            if !matches!(p.scheme.as_str(), "socks" | "socks5" | "socks5h") {
                return Err(other(format!(
                    "unsupported socks proxy type: {}:// (only socks://, socks5:// or socks5h:// are supported)",
                    p.scheme
                )));
            }
            let mut tcp = connect_nodelay(&p.host_port).await?;
            socks5_connect(&mut tcp, p.credentials.as_ref(), target).await?;
            Ok(tcp)
        } else if p.scheme == "http" {
            let mut tcp = connect_nodelay(&p.host_port).await?;
            http_connect(&mut tcp, p.credentials.as_ref(), target).await?;
            Ok(tcp)
        } else {
            Err(other(format!("unsupported proxy scheme: {}://", p.scheme)))
        }
    }
}

/// Go's net package dials with TCP_NODELAY on; without it Nagle holds each small write (the
/// proxy handshake, the SSH key exchange) until the peer's delayed ACK, about 40 ms apiece.
async fn connect_nodelay(addr: &str) -> io::Result<TcpStream> {
    let tcp = TcpStream::connect(addr).await?;
    tcp.set_nodelay(true)?;
    Ok(tcp)
}

fn other(msg: String) -> io::Error {
    io::Error::other(msg)
}

/// Go `net/url` unescaping: `%XX` sequences only (`+` is literal outside queries).
fn percent_decode(s: &str) -> Result<String, String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = b
                .get(i + 1..i + 3)
                .filter(|h| h.iter().all(u8::is_ascii_hexdigit));
            let Some(h) = hex else {
                let bad = &s[i..s.len().min(i + 3)];
                return Err(format!("invalid URL escape {bad:?}"));
            };
            out.push(u8::from_str_radix(std::str::from_utf8(h).unwrap(), 16).unwrap());
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

fn base64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in input.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// `CONNECT target` through an HTTP proxy, with Basic auth when the URL has credentials.
async fn http_connect<S>(
    s: &mut S,
    creds: Option<&(String, String)>,
    target: &str,
) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut req = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if let Some((user, pass)) = creds {
        let token = base64(format!("{user}:{pass}").as_bytes());
        req.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).await?;
    // Byte-wise so nothing after the response head is consumed.
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(s.read_u8().await?);
    }
    let head = String::from_utf8_lossy(&head);
    let status = head.lines().next().unwrap_or("");
    match status.split_whitespace().nth(1) {
        Some("200") => Ok(()),
        _ => Err(other(format!(
            "proxy CONNECT failed: {}",
            status.split_once(' ').map_or(status, |(_, s)| s)
        ))),
    }
}

/// SOCKS5 CONNECT (RFC 1928/1929), as `golang.org/x/net/proxy.SOCKS5` does it: no-auth, plus
/// username/password when credentials are present; the proxy resolves host names.
async fn socks5_connect<S>(
    s: &mut S,
    creds: Option<&(String, String)>,
    target: &str,
) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let methods: &[u8] = if creds.is_some() { &[0, 2] } else { &[0] };
    s.write_all(&[&[5, methods.len() as u8], methods].concat())
        .await?;
    let mut reply = [0u8; 2];
    s.read_exact(&mut reply).await?;
    if reply[0] != 5 {
        return Err(other("socks: unexpected protocol version".into()));
    }
    match (reply[1], creds) {
        (0, _) => {}
        (2, Some((user, pass))) => {
            if user.len() > 255 || pass.len() > 255 {
                return Err(other("socks: username/password too long".into()));
            }
            let mut auth = vec![1, user.len() as u8];
            auth.extend(user.as_bytes());
            auth.push(pass.len() as u8);
            auth.extend(pass.as_bytes());
            s.write_all(&auth).await?;
            let mut status = [0u8; 2];
            s.read_exact(&mut status).await?;
            if status[1] != 0 {
                return Err(other(
                    "socks: username/password authentication failed".into(),
                ));
            }
        }
        (0xff, _) => return Err(other("socks: no acceptable authentication methods".into())),
        (m, _) => {
            return Err(other(format!(
                "socks: unsupported authentication method {m}"
            )));
        }
    }
    let (host, port) = target
        .rsplit_once(':')
        .and_then(|(h, p)| Some((h.trim_matches(['[', ']']), p.parse::<u16>().ok()?)))
        .ok_or_else(|| other(format!("socks: bad target {target}")))?;
    let mut req = vec![5, 1, 0];
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => req.extend([&[1][..], &ip.octets()].concat()),
        Ok(IpAddr::V6(ip)) => req.extend([&[4][..], &ip.octets()].concat()),
        Err(_) => {
            if host.len() > 255 {
                return Err(other("socks: destination hostname too long".into()));
            }
            req.extend([3, host.len() as u8]);
            req.extend(host.as_bytes());
        }
    }
    req.extend(port.to_be_bytes());
    s.write_all(&req).await?;
    let mut head = [0u8; 4];
    s.read_exact(&mut head).await?;
    if head[1] != 0 {
        return Err(other(format!(
            "socks connect failed: reply code {}",
            head[1]
        )));
    }
    let skip = match head[3] {
        1 => 4,
        4 => 16,
        3 => usize::from(s.read_u8().await?),
        _ => return Err(other("socks: unknown address type".into())),
    } + 2;
    let mut rest = vec![0u8; skip];
    s.read_exact(&mut rest).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Go's net package sets TCP_NODELAY on every dialled socket. Without it Nagle holds each
    /// small SSH handshake write until the peer's delayed ACK, a ~40 ms stall per round trip
    /// that made the Rust client take ~90 ms to connect (bead pf-0gu).
    #[tokio::test]
    async fn dial_disables_nagle() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = listener.local_addr().unwrap().to_string();
        let tcp = Proxy::dial(None, &target).await.unwrap();
        assert!(tcp.nodelay().unwrap(), "TCP_NODELAY is off");
    }

    #[test]
    fn parses_scheme_credentials_and_host() {
        let p = Proxy::parse("socks5://su:s%23p@127.0.0.1:1080").unwrap();
        assert_eq!(p.scheme, "socks5");
        assert_eq!(p.host_port, "127.0.0.1:1080");
        assert_eq!(p.credentials, Some(("su".into(), "s#p".into())));
        assert_eq!(Proxy::parse("http://h:1").unwrap().credentials, None);
    }

    #[test]
    fn bad_escape_is_an_invalid_proxy_url() {
        let e = Proxy::parse("http://%zz").unwrap_err();
        assert!(e.starts_with("Invalid proxy URL ("), "{e}");
        assert!(e.contains("invalid URL escape"), "{e}");
    }

    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(base64(b"pu:pp"), "cHU6cHA=");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
    }

    #[tokio::test]
    async fn unsupported_socks_scheme_fails_at_dial() {
        let p = Proxy::parse("socks4://127.0.0.1:1").unwrap();
        let e = Proxy::dial(Some(&p), "127.0.0.1:2").await.unwrap_err();
        assert!(
            e.to_string().contains("unsupported socks proxy type"),
            "{e}"
        );
    }
}
