//! The HTTP `CONNECT` front of the proxies (0007 §8, 0013 §5): the head's target, and the
//! status line a refused request is answered with. What a `CONNECT` opens is the caller's.

use std::io;

use tokio::io::{AsyncWrite, AsyncWriteExt};

/// The largest request head the proxy reads.
pub const MAX_HEAD: usize = 16 * 1024;

/// The status line a failed or refused request is answered with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status(pub u16, pub &'static str);

pub const BAD_REQUEST: Status = Status(400, "Bad Request");

/// Answer with `status` and close.
pub async fn respond<W: AsyncWrite + Unpin>(
    conn: &mut W,
    Status(code, reason): Status,
) -> io::Result<()> {
    let response =
        format!("HTTP/1.1 {code} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    conn.write_all(response.as_bytes()).await?;
    conn.shutdown().await
}

/// The `host` and `port` of a `CONNECT` request's head, or the status to refuse it with.
pub fn parse_connect(head: &[u8]) -> Result<(String, u16), Status> {
    let head = std::str::from_utf8(head).map_err(|_| BAD_REQUEST)?;
    let line = head.lines().next().unwrap_or_default();
    let [method, target, version] = line.split(' ').collect::<Vec<_>>()[..] else {
        return Err(BAD_REQUEST);
    };
    if !version.starts_with("HTTP/") {
        return Err(BAD_REQUEST);
    }
    if method != "CONNECT" {
        return Err(Status(405, "Method Not Allowed"));
    }
    let (host, port) = target.rsplit_once(':').ok_or(BAD_REQUEST)?;
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    let port = port.parse().map_err(|_| BAD_REQUEST)?;
    if host.is_empty() {
        return Err(BAD_REQUEST);
    }
    Ok((host.to_owned(), port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connect_names_its_host_and_port() {
        let ok = |head: &str| parse_connect(head.as_bytes()).unwrap();
        assert_eq!(
            ok("CONNECT db.example.org:5432 HTTP/1.1\r\nHost: db.example.org:5432\r\n\r\n"),
            ("db.example.org".into(), 5432)
        );
        assert_eq!(
            ok("CONNECT 10.0.0.5:443 HTTP/1.0\r\n\r\n"),
            ("10.0.0.5".into(), 443)
        );
        assert_eq!(
            ok("CONNECT [fd00::5]:22 HTTP/1.1\r\n\r\n"),
            ("fd00::5".into(), 22)
        );
    }

    #[test]
    fn other_requests_are_refused_with_a_status() {
        let refused = |head: &str| parse_connect(head.as_bytes()).unwrap_err();
        assert_eq!(
            refused("GET http://example.org/ HTTP/1.1\r\n\r\n"),
            Status(405, "Method Not Allowed")
        );
        for bad in [
            "CONNECT example.org HTTP/1.1\r\n\r\n",
            "CONNECT example.org:http HTTP/1.1\r\n\r\n",
            "CONNECT :80 HTTP/1.1\r\n\r\n",
            "CONNECT\r\n\r\n",
            "\u{ff}\r\n\r\n",
        ] {
            assert_eq!(refused(bad), Status(400, "Bad Request"), "{bad:?}");
        }
    }
}
