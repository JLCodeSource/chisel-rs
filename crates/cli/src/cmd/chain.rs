//! `--chain` (decision 0012 §1): the jump hops of a one-command chain, as a comma-separated
//! list of servers or as `@file`, turned into the library's [`Hop`]s.

use chisel_rs::client::Hop;

/// Decision 0012 §1: more would almost certainly be a mistake, and each hop nests one more
/// SSH session.
const MAX_HOPS: usize = 16;

/// What list-form hops take from the last hop's flags (maintainer's answer 3): its TLS
/// verification options, which are usually the same across one organisation's servers.
#[derive(Debug, Clone, Copy)]
pub struct Inherited<'a> {
    /// `--tls-ca`.
    pub tls_ca: &'a str,
    /// `--tls-skip-verify`.
    pub tls_skip_verify: bool,
}

/// `--chain url1,url2`: one hop per server, with only the inherited TLS options.
fn list(spec: &str, inherited: Inherited<'_>) -> Result<Vec<Hop>, String> {
    let hops = spec
        .split(',')
        .map(str::trim)
        .enumerate()
        .map(|(i, server)| {
            if server.is_empty() {
                return Err(format!("--chain: hop {} has no server", i + 1));
            }
            let mut hop = Hop::default();
            hop.server = server.to_string();
            hop.tls.ca = inherited.tls_ca.to_string();
            hop.tls.skip_verify = inherited.tls_skip_verify;
            Ok(hop)
        })
        .collect::<Result<Vec<_>, _>>()?;
    at_most_max(hops)
}

fn at_most_max(hops: Vec<Hop>) -> Result<Vec<Hop>, String> {
    if hops.len() > MAX_HOPS {
        return Err(format!(
            "--chain: at most {MAX_HOPS} jump hops, got {}",
            hops.len()
        ));
    }
    Ok(hops)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inherited() -> Inherited<'static> {
        Inherited {
            tls_ca: "/etc/chisel/ca.pem",
            tls_skip_verify: true,
        }
    }

    /// Maintainer's answer 3: list hops inherit the TLS verification options, and nothing
    /// else (no auth, fingerprint, headers or client certificate).
    #[test]
    fn list_hops_are_servers_with_the_tls_verification_options() {
        let hops = list("a.example:8080, https://b.internal:9090", inherited()).unwrap();
        let servers: Vec<_> = hops.iter().map(|h| h.server.as_str()).collect();
        assert_eq!(servers, ["a.example:8080", "https://b.internal:9090"]);
        for hop in &hops {
            assert_eq!(hop.tls.ca, "/etc/chisel/ca.pem");
            assert!(hop.tls.skip_verify);
            assert!(hop.auth.is_empty() && hop.fingerprint.is_empty());
            assert!(hop.headers.is_empty() && hop.tls.cert.is_empty());
        }
    }

    #[test]
    fn an_empty_list_entry_is_an_error() {
        assert_eq!(
            list("a:1,,b:2", inherited()).unwrap_err(),
            "--chain: hop 2 has no server"
        );
    }

    fn env(name: &str) -> Option<String> {
        (name == "HOP2_AUTH").then(|| "bob:secret".to_string())
    }

    /// Decision 0012 §1: a hop's settings in the chain file are `chisel client`'s
    /// per-connection flags, with `hostname` and `tls.sni` handled as `--hostname`/`--sni` are,
    /// and `auth_env` naming the variable that holds `user:pass` (maintainer's answer 4).
    #[test]
    fn a_chain_file_sets_each_hops_settings() {
        let json = r#"{"hops": [
            {"server": "https://a.example:8080", "auth": "alice:pw", "fingerprint": "fp",
             "headers": ["x-team: ops"], "hostname": "a.example",
             "tls": {"ca": "/ca.pem", "cert": "/c.pem", "key": "/k.pem"}, "keepalive": "10s"},
            {"server": "b.internal:9090", "auth_env": "HOP2_AUTH",
             "tls": {"sni": "b.example", "skip_verify": true}}
        ]}"#;
        let hops = file_hops(json, &env).unwrap();
        let (a, b) = (&hops[0], &hops[1]);
        assert_eq!(a.server, "https://a.example:8080");
        assert_eq!(
            (a.auth.as_str(), a.fingerprint.as_str()),
            ("alice:pw", "fp")
        );
        assert_eq!(
            a.headers,
            [
                ("X-Team".to_string(), "ops".to_string()),
                ("Host".to_string(), "a.example".to_string())
            ]
        );
        assert_eq!(a.tls.server_name, "a.example");
        assert_eq!(
            (a.tls.ca.as_str(), a.tls.cert.as_str(), a.tls.key.as_str()),
            ("/ca.pem", "/c.pem", "/k.pem")
        );
        assert_eq!(a.keepalive, std::time::Duration::from_secs(10));
        assert_eq!(b.auth, "bob:secret");
        assert_eq!(b.tls.server_name, "b.example");
        assert!(b.tls.skip_verify && b.headers.is_empty());
        assert_eq!(b.keepalive, std::time::Duration::from_secs(25));
    }

    /// The file is strict, like 0006's identities file, and every error names the hop.
    #[test]
    fn chain_file_errors_name_the_hop() {
        let fails = |json: &str| file_hops(json, &env).unwrap_err();
        for (json, want) in [
            (
                r#"{"hops":[{"server":"a:1"},{"server":"b:2","proxy":"x"}]}"#,
                "hop 2: unknown field `proxy`",
            ),
            (
                r#"{"hops":[{"auth":"a:b"}]}"#,
                "hop 1: missing field `server`",
            ),
            (
                r#"{"hops":[{"server":"a:1","auth":"a:b","auth_env":"HOP2_AUTH"}]}"#,
                "hop 1: set auth or auth_env, not both",
            ),
            (
                r#"{"hops":[{"server":"a:1","auth_env":"NOPE"}]}"#,
                "hop 1: auth_env NOPE is not set",
            ),
            (
                r#"{"hops":[{"server":"a:1","keepalive":"soon"}]}"#,
                "hop 1: invalid keepalive",
            ),
            (
                r#"{"hops":[{"server":"a:1","headers":["nocolon"]}]}"#,
                "hop 1: Invalid header",
            ),
            (r#"{"hops":[]}"#, "no hops"),
            (r#"{"hop":[]}"#, "unknown field `hop`"),
        ] {
            let got = fails(json);
            assert!(got.starts_with(want), "{json}: {got}");
        }
    }

    /// Decision 0012 §1: at most 16 jump hops.
    #[test]
    fn a_chain_has_at_most_sixteen_jump_hops() {
        let sixteen = vec!["h:1"; 16].join(",");
        assert_eq!(list(&sixteen, inherited()).unwrap().len(), 16);
        let seventeen = vec!["h:1"; 17].join(",");
        assert_eq!(
            list(&seventeen, inherited()).unwrap_err(),
            "--chain: at most 16 jump hops, got 17"
        );
    }
}
