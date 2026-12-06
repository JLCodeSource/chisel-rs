//! Userspace mode's HTTP proxy (0007 §8, crs-10g.3): each `CONNECT host:port` becomes a
//! `vpn-tcp@D` flow through [`Vpn::connect`], for apps that speak HTTP proxies but not SOCKS5.

use std::io;

/// The status line a failed or refused request is answered with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Status(pub u16, pub &'static str);

/// The `host` and `port` of a `CONNECT` request's head, or the status to refuse it with.
pub(crate) fn parse_connect(head: &[u8]) -> Result<(String, u16), Status> {
    let _ = head;
    Err(Status(500, "Internal Server Error"))
}

/// The status that names why a flow did not open.
pub(crate) fn status_for(e: &io::Error) -> Status {
    let _ = e;
    Status(500, "Internal Server Error")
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

    #[test]
    fn each_flow_error_has_its_status() {
        let status = |kind| status_for(&io::Error::new(kind, "x")).0;
        assert_eq!(status(io::ErrorKind::PermissionDenied), 403);
        assert_eq!(status(io::ErrorKind::NetworkUnreachable), 403);
        assert_eq!(status(io::ErrorKind::TimedOut), 504);
        assert_eq!(status(io::ErrorKind::ConnectionRefused), 502);
        assert_eq!(status(io::ErrorKind::NotFound), 502);
        assert_eq!(status(io::ErrorKind::NotConnected), 503);
    }
}
