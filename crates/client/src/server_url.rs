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
    /// The URL has a `user:pass@`. Go keeps it, and gorilla/websocket refuses a URL with one
    /// ("User name and password are not allowed in websocket URIs"), so no connection attempt
    /// can succeed: the credentials are never used, and never sent.
    pub userinfo: bool,
}

impl ServerUrl {
    /// The host without its port, as the TLS server name.
    pub fn host(&self) -> &str {
        let host = self
            .host_port
            .rsplit_once(':')
            .map_or(&*self.host_port, |(h, _)| h);
        host.trim_start_matches('[').trim_end_matches(']')
    }

    /// The normalised `ws://host:port/path` form, as the Go client logs it.
    pub fn to_url(&self) -> String {
        let scheme = if self.tls { "wss" } else { "ws" };
        let path = if self.path == "/" { "" } else { &self.path };
        format!("{scheme}://{}{path}", self.host_port)
    }
}

/// Mirrors Go's `NewClient` URL handling: default `http://`, `http`->`ws`, default port.
pub fn parse_server_url(server: &str) -> Result<ServerUrl, String> {
    let full = if server.starts_with("http") {
        server.to_string()
    } else {
        format!("http://{server}")
    };
    let (scheme, rest) = full
        .split_once("://")
        .ok_or_else(|| format!("invalid server URL: {server}"))?;
    let tls = scheme.replacen("http", "ws", 1) == "wss";
    let split = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(split);
    let (userinfo, host) = match authority.rsplit_once('@') {
        Some((_, host)) => (true, host),
        None => (false, authority),
    };
    if host.is_empty() {
        return Err(format!("invalid server URL: {server}"));
    }
    let has_port = host
        .rsplit_once(':')
        .is_some_and(|(_, p)| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let host_port = match (has_port, tls) {
        (true, _) => host.to_string(),
        (false, true) => format!("{host}:443"),
        (false, false) => format!("{host}:80"),
    };
    let path = if tail.starts_with('/') {
        tail.to_string()
    } else {
        format!("/{tail}")
    };
    Ok(ServerUrl {
        tls,
        host_port,
        path,
        userinfo,
    })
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
    fn userinfo_is_noted_and_left_out_of_the_host() {
        let u = parse_server_url("http://alice:secret@example.com:8080").unwrap();
        assert!(u.userinfo);
        assert_eq!(u.host_port, "example.com:8080");
        assert!(!parse_server_url("example.com:8080").unwrap().userinfo);
    }

    #[test]
    fn empty_host_is_an_error() {
        assert!(parse_server_url("http://").is_err());
    }

    #[test]
    fn host_drops_the_port_and_ipv6_brackets() {
        let host = |s: &str| parse_server_url(s).unwrap().host().to_string();
        assert_eq!(host("https://example.com"), "example.com");
        assert_eq!(host("https://localhost:8443/x"), "localhost");
        assert_eq!(host("https://[::1]:8443"), "::1");
    }
}
