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
