//! `--chain` (decision 0012 §1): the jump hops of a one-command chain, as a comma-separated
//! list of servers or as `@file`, turned into the library's [`Hop`]s.

use chisel_rs::client::Hop;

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
