//! Normalisation of the `<server>` argument (`client/client.go:75-92`).

/// Where to dial and what to ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerUrl {
    /// `wss` (TLS) rather than `ws`.
    pub tls: bool,
    /// `host:port`, with the default port applied.
    pub host_port: String,
    /// Request path including any query; at least `/`.
    pub path: String,
}

impl ServerUrl {
    /// The normalised `ws://host:port/path` form, as the Go client logs it.
    pub fn to_url(&self) -> String {
        let scheme = if self.tls { "wss" } else { "ws" };
        let path = if self.path == "/" { "" } else { &self.path };
        format!("{scheme}://{}{path}", self.host_port)
    }
}

/// Mirrors Go's `NewClient` URL handling: default `http://`, `http`->`ws`, default port.
pub fn parse_server_url(_server: &str) -> Result<ServerUrl, String> {
    unimplemented!("parse_server_url")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn norm(s: &str) -> String {
        parse_server_url(s).unwrap().to_url()
    }

    #[test]
    fn bare_host_port_gets_ws_scheme() {
        assert_eq!(norm("127.0.0.1:8080"), "ws://127.0.0.1:8080");
    }

    #[test]
    fn default_ports() {
        assert_eq!(norm("example.com"), "ws://example.com:80");
        assert_eq!(norm("https://example.com"), "wss://example.com:443");
        assert_eq!(norm("http://example.com"), "ws://example.com:80");
    }

    #[test]
    fn path_and_query_are_kept() {
        let u = parse_server_url("http://h:9/tunnel?x=1").unwrap();
        assert_eq!(u.host_port, "h:9");
        assert_eq!(u.path, "/tunnel?x=1");
        assert!(!u.tls);
        assert_eq!(parse_server_url("h:1").unwrap().path, "/");
    }

    #[test]
    fn https_is_tls() {
        assert!(parse_server_url("https://h:1").unwrap().tls);
    }

    #[test]
    fn empty_host_is_an_error() {
        assert!(parse_server_url("http://").is_err());
    }
}
