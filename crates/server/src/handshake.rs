//! The server half of the `config` handshake (`server_handler.go:105-148`).

use chisel_core::config::Config;
use chisel_core::remote::{Remote, l4_proto};
use chisel_core::users::User;

/// Decode and validate a client's `config` payload. `Err` is the text sent back in the
/// failure reply, prefixed `server: ` as Go's `Errorf` does.
pub fn check_config(
    payload: &[u8],
    user: Option<&User>,
    allow_reverse: bool,
    can_listen: &dyn Fn(&Remote) -> bool,
) -> Result<Config, String> {
    let cfg = Config::decode(payload).map_err(|_| "server: invalid config".to_string())?;
    for r in &cfg.remotes {
        if let Some(user) = user {
            let addr = r.user_addr();
            if !user.has_access(&addr) {
                return Err(format!("server: access to '{addr}' denied"));
            }
        }
        if r.reverse && !allow_reverse {
            return Err("server: Reverse port forwarding not enabled on server".into());
        }
        if r.reverse && !can_listen(r) {
            return Err(format!("server: Server cannot listen on {r}"));
        }
    }
    Ok(cfg)
}

/// The `(client, server)` versions to log as "Client version differs", or `None`
/// (`server_handler.go:114-123`). Like Go's `cv`/`sv`, both lose a leading `v`, which is
/// then ignored, and unset or `0.0.0*` dev builds on either side never count.
pub fn version_mismatch<'a>(client: &'a str, server: &'a str) -> Option<(&'a str, &'a str)> {
    let client = client.strip_prefix('v').unwrap_or(client);
    let server = server.strip_prefix('v').unwrap_or(server);
    let dev = |v: &str| v.is_empty() || v.starts_with("0.0.0");
    (client != server && !dev(client) && !dev(server)).then_some((client, server))
}

/// The per-channel ACL (`tunnel_out_ssh.go:50-58`): the destination without its `/tcp` or
/// `/udp` suffix must match the user's patterns. No user means no ACL.
pub fn channel_allowed(user: Option<&User>, remote: &str) -> bool {
    let (addr, _proto) = l4_proto(remote);
    user.is_none_or(|u| u.has_access(&addr))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use chisel_core::remote::decode_remote;
    use chisel_core::users::parse_authfile;

    /// The JSON a Go client would send for these remote strings.
    pub(crate) fn payload(remotes: &[&str]) -> Vec<u8> {
        let remotes: Vec<_> = remotes
            .iter()
            .map(|r| {
                let r = decode_remote(r).unwrap();
                serde_json::json!({
                    "LocalHost": r.local_host, "LocalPort": r.local_port, "LocalProto": r.local_proto,
                    "RemoteHost": r.remote_host, "RemotePort": r.remote_port,
                    "RemoteProto": r.remote_proto, "Socks": r.socks, "UDPSocks": r.udpsocks,
                    "Reverse": r.reverse, "Stdio": r.stdio,
                })
            })
            .collect();
        serde_json::to_vec(&serde_json::json!({"Version": "0.0.0-src", "Remotes": remotes}))
            .unwrap()
    }

    fn user(addr_regex: &str) -> User {
        let file = format!(r#"{{"u:p": ["{}"]}}"#, addr_regex.replace('\\', "\\\\"));
        parse_authfile(&file).unwrap().remove(0)
    }

    const LISTEN_OK: &dyn Fn(&Remote) -> bool = &|_| true;

    #[test]
    fn plain_remotes_pass_without_auth() {
        let cfg = check_config(
            &payload(&["3000:example.com:80", "socks"]),
            None,
            false,
            LISTEN_OK,
        );
        assert_eq!(cfg.unwrap().remotes.len(), 2);
    }

    #[test]
    fn undecodable_payload_is_invalid_config() {
        let err = check_config(b"{", None, false, LISTEN_OK).unwrap_err();
        assert_eq!(err, "server: invalid config");
    }

    #[test]
    fn user_needs_access_to_every_remote() {
        let u = user(r"^example\.com:80$");
        let ok = check_config(
            &payload(&["3000:example.com:80"]),
            Some(&u),
            false,
            LISTEN_OK,
        );
        assert!(ok.is_ok());
        let err = check_config(
            &payload(&["3000:example.com:80", "3001:other.com:81"]),
            Some(&u),
            false,
            LISTEN_OK,
        )
        .unwrap_err();
        assert_eq!(err, "server: access to 'other.com:81' denied");
    }

    #[test]
    fn reverse_needs_the_flag() {
        let err =
            check_config(&payload(&["R:2222:localhost:22"]), None, false, LISTEN_OK).unwrap_err();
        assert_eq!(err, "server: Reverse port forwarding not enabled on server");
        assert!(check_config(&payload(&["R:2222:localhost:22"]), None, true, LISTEN_OK).is_ok());
    }

    #[test]
    fn reverse_needs_a_listenable_local_address() {
        let err = check_config(
            &payload(&["R:127.0.0.1:2222:localhost:22"]),
            None,
            true,
            &|_| false,
        )
        .unwrap_err();
        assert_eq!(
            err,
            "server: Server cannot listen on R:127.0.0.1:2222=>localhost:22"
        );
    }

    #[test]
    fn access_is_checked_before_the_reverse_flag() {
        // Reverse remotes are matched as "R:<local-host>:<local-port>".
        let u = user(r"^example\.com:80$");
        let err = check_config(
            &payload(&["R:127.0.0.1:2222:localhost:22"]),
            Some(&u),
            false,
            LISTEN_OK,
        )
        .unwrap_err();
        assert_eq!(err, "server: access to 'R:127.0.0.1:2222' denied");
        let u = user(r"^R:127\.0\.0\.1:2222$");
        let err = check_config(
            &payload(&["R:127.0.0.1:2222:localhost:22"]),
            Some(&u),
            false,
            LISTEN_OK,
        )
        .unwrap_err();
        assert_eq!(err, "server: Reverse port forwarding not enabled on server");
    }

    #[test]
    fn channels_are_checked_against_the_destination_without_its_protocol() {
        assert!(channel_allowed(None, "anything:1"));
        let u = user(r"^example\.com:80$");
        assert!(channel_allowed(Some(&u), "example.com:80"));
        assert!(!channel_allowed(Some(&u), "example.com:81"));
        let u = user(r"^1\.1\.1\.1:53$");
        assert!(channel_allowed(Some(&u), "1.1.1.1:53/udp"));
        assert!(!channel_allowed(Some(&u), "1.1.1.1:54/udp"));
        // socks channels are matched against the well-known token.
        let u = user("^socks$");
        assert!(channel_allowed(Some(&u), "socks"));
        assert!(!channel_allowed(Some(&u), "example.com:80"));
    }

    #[test]
    fn differing_release_versions_are_reported() {
        assert!(version_mismatch("1.10.0", "1.11.1").is_some());
        assert!(version_mismatch("1.11.1", "1.11.1").is_none());
    }

    #[test]
    fn a_leading_v_is_ignored() {
        assert!(version_mismatch("v1.11.1", "1.11.1").is_none());
        assert!(version_mismatch("1.11.1", "v1.11.1").is_none());
        assert_eq!(
            version_mismatch("v1.10.0", "1.11.1"),
            Some(("1.10.0", "1.11.1"))
        );
    }

    #[test]
    fn dev_builds_never_differ() {
        assert!(version_mismatch("", "1.11.1").is_none());
        assert!(version_mismatch("1.11.1", "").is_none());
        assert!(version_mismatch("0.0.0-src", "1.11.1").is_none());
        assert!(version_mismatch("1.11.1", "0.0.0-src").is_none());
        assert!(version_mismatch("v0.0.0-dev", "1.11.1").is_none());
    }
}
