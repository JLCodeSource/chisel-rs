//! The shared allow/deny rule grammar and its evaluator (decision 0013 §10): one compact
//! form, `[FROM ->] TO[:PORTS][/PROTO]`, and one JSON object form, and one function that
//! decides a flow. chisel-rs only: used by the reverse VPN first (0013 §14 step 1).

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mappings::Proto;
    use crate::prefix::Prefix;
    use std::net::{IpAddr, SocketAddr};

    fn rule(s: &str) -> Rule {
        s.parse().unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    fn rules(list: &[&str]) -> Vec<Rule> {
        list.iter().map(|s| rule(s)).collect()
    }

    fn net(s: &str) -> Prefix {
        s.parse().unwrap()
    }

    fn flow<'a>(consumer: Consumer<'a>, dst: &str, proto: Proto) -> Flow<'a> {
        Flow {
            consumer,
            dst: dst.parse::<SocketAddr>().unwrap(),
            proto,
        }
    }

    fn alice() -> Consumer<'static> {
        Consumer::Identity {
            name: "alice",
            address: Some("100.64.0.9".parse::<IpAddr>().unwrap()),
        }
    }

    fn ok(grant: &[&str], deny: &[&str], global: &Lists, f: &Flow) -> bool {
        evaluate(&rules(grant), &rules(deny), global, f).is_ok()
    }

    fn denial(grant: &[&str], deny: &[&str], global: &Lists, f: &Flow) -> String {
        evaluate(&rules(grant), &rules(deny), global, f)
            .unwrap_err()
            .to_string()
    }

    /// 0013 §10: `TO[:PORTS][/PROTO]`, with an optional `FROM ->`; a host is `/32`.
    #[test]
    fn the_compact_form_reads_and_prints() {
        for (text, shown) in [
            ("192.168.1.0/24", "192.168.1.0/24"),
            ("192.168.1.0/24:22,443/tcp", "192.168.1.0/24:22,443/tcp"),
            ("10.0.0.0/8/udp", "10.0.0.0/8/udp"),
            ("10.1.2.3:8000-8099", "10.1.2.3/32:8000-8099"),
            ("fd00::/8", "fd00::/8"),
            ("fd00::5/128:53/udp", "fd00::5/128:53/udp"),
            ("ops-* -> 10.0.0.0/8:22", "ops-* -> 10.0.0.0/8:22"),
            ("@local->10.0.0.0/8", "@local -> 10.0.0.0/8"),
            ("@any -> *", "@any -> *"),
            ("100.64.0.0/16 -> *:443/tcp", "100.64.0.0/16 -> *:443/tcp"),
        ] {
            assert_eq!(rule(text).to_string(), shown, "{text}");
            assert_eq!(rule(shown), rule(text), "{text}");
        }
    }

    /// Whole-octet wildcards are sugar for a CIDR; anything else fails the load.
    #[test]
    fn octet_wildcards_are_cidr_sugar() {
        for (text, cidr) in [
            ("10.*", "10.0.0.0/8"),
            ("10.*.*.*", "10.0.0.0/8"),
            ("10.1.*.*", "10.1.0.0/16"),
            ("192.168.1.*", "192.168.1.0/24"),
            ("192.168.*:22/tcp", "192.168.0.0/16:22/tcp"),
        ] {
            assert_eq!(rule(text), rule(cidr), "{text}");
            assert_eq!(rule(text).to_string(), rule(cidr).to_string(), "{text}");
        }
        for bad in [
            "10.*.1.*",
            "1*.2.3.4",
            "10.1.2.3.*",
            "300.*",
            "*.1",
            "fd00::*",
        ] {
            let err = bad.parse::<Rule>().unwrap_err();
            assert!(
                err.contains(&format!("invalid rule {bad:?}")),
                "{bad}: {err}"
            );
        }
    }

    #[test]
    fn a_bad_rule_names_itself_and_why() {
        for (bad, why) in [
            ("", "no destination"),
            ("ops-* ->", "no destination"),
            ("10.0.0.0/8:", "ports"),
            ("10.0.0.0/8:0", "ports"),
            ("10.0.0.0/8:9-1", "ports"),
            ("10.0.0.0/8:22/icmp", "protocol"),
            ("10.0.0.1/8", "bits set beyond"),
            ("@nobody -> 10.0.0.0/8", "unknown source"),
            ("-> 10.0.0.0/8", "no source"),
            ("example.com", "not an address"),
        ] {
            let err = bad.parse::<Rule>().unwrap_err();
            assert!(
                err.contains(&format!("invalid rule {bad:?}")),
                "{bad}: {err}"
            );
            assert!(err.contains(why), "{bad}: {err}");
        }
    }

    /// The JSON object form is the compact one's twin; unknown fields fail.
    #[test]
    fn the_json_form_matches_the_compact_form() {
        let json: Rule = serde_json::from_str(
            r#"{"from":"ops-*","to":"192.168.1.0/24","ports":"22,443","proto":"tcp"}"#,
        )
        .unwrap();
        assert_eq!(json, rule("ops-* -> 192.168.1.0/24:22,443/tcp"));
        let bare: Rule = serde_json::from_str(r#"{"to":"10.*"}"#).unwrap();
        assert_eq!(bare, rule("10.0.0.0/8"));
        for bad in [
            r#"{"to":"10.0.0.0/8","bogus":1}"#,
            r#"{"from":"a"}"#,
            r#"{"to":"10.*.1.*"}"#,
            r#"{"to":"10.0.0.0/8","ports":"x"}"#,
            r#"{"to":"10.0.0.0/8","proto":"icmp"}"#,
        ] {
            assert!(serde_json::from_str::<Rule>(bad).is_err(), "{bad}");
        }
        let lists: Lists =
            serde_json::from_str(r#"{"allow":[{"to":"10.*"}],"deny":[{"to":"10.1.*"}]}"#).unwrap();
        assert_eq!(
            (lists.allow.as_ref().map(Vec::len), lists.deny.len()),
            (Some(1), 1)
        );
        assert_eq!(
            serde_json::from_str::<Lists>("{}").unwrap(),
            Lists::default()
        );
        assert!(serde_json::from_str::<Lists>(r#"{"permit":[]}"#).is_err());
    }

    /// `*` any run of characters, `?` one, nothing else: no regexes.
    #[test]
    fn identity_globs_match_names_only() {
        for (pat, name, want) in [
            ("*", "alice", true),
            ("*", "", true),
            ("ops-*", "ops-1", true),
            ("ops-*", "ops-", true),
            ("ops-*", "dev-ops-1", false),
            ("a?ice", "alice", true),
            ("a?ice", "aice", false),
            ("*-gw", "office-gw", true),
            ("a*c*e", "abcde", true),
            ("a*c*e", "abde", false),
            ("a.c", "abc", false),
            ("[ab]", "a", false),
            ("alice", "alice", true),
            ("alice", "Alice", false),
        ] {
            assert_eq!(glob_match(pat, name), want, "{pat} vs {name:?}");
        }
    }

    /// Who a rule speaks for: `*` and globs are identities, `@local` the server's own
    /// proxies, `@any` all of them, a CIDR the consumer's pool address.
    #[test]
    fn a_source_selects_the_consumer() {
        let tcp = |c: Consumer<'_>| flow(c, "10.1.2.3:22", Proto::Tcp);
        let global = Lists::default();
        let bob = Consumer::Identity {
            name: "bob",
            address: None,
        };
        for (grant, who, want) in [
            ("alice -> 10.0.0.0/8", alice(), true),
            ("alice -> 10.0.0.0/8", bob, false),
            ("10.0.0.0/8", bob, true),
            ("* -> 10.0.0.0/8", bob, true),
            ("* -> 10.0.0.0/8", Consumer::Local, false),
            ("@local -> 10.0.0.0/8", Consumer::Local, true),
            ("@local -> 10.0.0.0/8", alice(), false),
            ("@any -> 10.0.0.0/8", Consumer::Local, true),
            ("@any -> 10.0.0.0/8", bob, true),
            ("100.64.0.0/16 -> 10.0.0.0/8", alice(), true),
            ("100.65.0.0/16 -> 10.0.0.0/8", alice(), false),
            ("100.64.0.0/16 -> 10.0.0.0/8", bob, false),
            ("100.64.0.0/16 -> 10.0.0.0/8", Consumer::Local, false),
        ] {
            assert_eq!(
                ok(&[grant], &[], &global, &tcp(who)),
                want,
                "{grant} for {who:?}"
            );
        }
    }

    /// 0013 §10 step 2: internal addresses first. A wildcard, in a grant or a list, never
    /// reopens them; only a rule wholly inside the block names them, and the global allow
    /// list must name them too.
    #[test]
    fn internal_addresses_are_refused_before_any_list() {
        let global = Lists::default();
        let metadata = flow(alice(), "169.254.169.254:80", Proto::Tcp);
        let local = flow(alice(), "127.0.0.1:8080", Proto::Tcp);
        for broad in ["*", "0.0.0.0/0", "@any -> *", "169.254.0.0/15", "127.*"] {
            assert_eq!(
                denial(&[broad], &[], &global, &metadata),
                "internal address",
                "{broad}"
            );
        }
        assert!(ok(&["169.254.169.254/32"], &[], &global, &metadata));
        assert!(ok(&["127.0.0.0/8:8080"], &[], &global, &local));
        assert!(!ok(&["127.0.0.0/8:8081"], &[], &global, &local));
        let wide = Lists {
            allow: Some(rules(&["*"])),
            deny: vec![],
        };
        assert_eq!(
            denial(&["127.0.0.1/32"], &[], &wide, &local),
            "internal address",
            "a global `*` does not name 127.0.0.1"
        );
        let named = Lists {
            allow: Some(rules(&["127.0.0.1/32"])),
            deny: vec![],
        };
        assert!(ok(&["127.0.0.1/32"], &[], &named, &local));
        let v6 = flow(alice(), "[::1]:22", Proto::Tcp);
        let mapped = flow(alice(), "[::ffff:127.0.0.1]:22", Proto::Tcp);
        assert!(!ok(&["::/0"], &[], &global, &v6));
        assert!(ok(&["::1/128"], &[], &global, &v6));
        assert!(!ok(&["0.0.0.0/0"], &[], &global, &mapped));
    }

    /// Deny wins over every allow, the global deny first, then the identity's.
    #[test]
    fn deny_wins() {
        let to = flow(alice(), "192.168.1.1:22", Proto::Tcp);
        let global = Lists {
            allow: None,
            deny: rules(&["ops-* -> 192.168.9.0/24"]),
        };
        assert!(ok(&["192.168.0.0/16"], &[], &global, &to));
        assert_eq!(
            denial(&["192.168.0.0/16"], &["192.168.1.1/32"], &global, &to),
            "deny[0]"
        );
        assert_eq!(
            denial(
                &["192.168.0.0/16"],
                &["10.*", "192.168.1.*:22"],
                &global,
                &to
            ),
            "deny[1]"
        );
        assert!(ok(
            &["192.168.0.0/16"],
            &["192.168.1.1/32:443"],
            &global,
            &to
        ));
        assert!(ok(
            &["192.168.0.0/16"],
            &["192.168.1.1/32/udp"],
            &global,
            &to
        ));
        let global = Lists {
            allow: None,
            deny: rules(&["alice -> 192.168.1.*"]),
        };
        assert_eq!(
            denial(&["192.168.0.0/16"], &["10.*"], &global, &to),
            "global deny[0]"
        );
        let other = flow(
            Consumer::Identity {
                name: "carol",
                address: None,
            },
            "192.168.1.1:22",
            Proto::Tcp,
        );
        assert!(
            ok(&["192.168.0.0/16"], &[], &global, &other),
            "the deny names alice"
        );
    }

    /// Grant AND the global allow list when one exists; without one, only the grant.
    #[test]
    fn the_grant_and_the_global_allow_must_both_permit() {
        let to = |dst| flow(alice(), dst, Proto::Tcp);
        let none = Lists::default();
        assert!(ok(&["10.0.0.0/8"], &[], &none, &to("10.1.1.1:22")));
        assert_eq!(
            denial(&["10.0.0.0/8"], &[], &none, &to("11.1.1.1:22")),
            "no allow rule"
        );
        let global = Lists {
            allow: Some(rules(&["10.1.0.0/16"])),
            deny: vec![],
        };
        assert!(ok(&["10.0.0.0/8"], &[], &global, &to("10.1.1.1:22")));
        assert_eq!(
            denial(&["10.0.0.0/8"], &[], &global, &to("10.2.1.1:22")),
            "global allow list"
        );
        assert_eq!(
            denial(&["11.0.0.0/8"], &[], &global, &to("10.1.1.1:22")),
            "no allow rule"
        );
        let empty = Lists {
            allow: Some(vec![]),
            deny: vec![],
        };
        assert_eq!(
            denial(&["10.0.0.0/8"], &[], &empty, &to("10.1.1.1:22")),
            "global allow list"
        );
        assert_eq!(denial(&[], &[], &none, &to("10.1.1.1:22")), "no allow rule");
    }

    /// Ports and protocol are part of each rule's match: `:443/tcp` never admits UDP.
    #[test]
    fn ports_and_protocol_are_inside_each_rule() {
        let none = Lists::default();
        let grant = ["10.0.0.0/8:22,8000-8099/tcp", "10.9.0.0/16/udp"];
        for (dst, proto, want) in [
            ("10.1.1.1:22", Proto::Tcp, true),
            ("10.1.1.1:8050", Proto::Tcp, true),
            ("10.1.1.1:22", Proto::Udp, false),
            ("10.1.1.1:23", Proto::Tcp, false),
            ("10.9.1.1:1", Proto::Udp, true),
            ("10.9.1.1:1", Proto::Tcp, false),
            ("10.1.1.1:443", Proto::Tcp, false),
            ("10.1.1.1:1000", Proto::Tcp, false),
        ] {
            assert_eq!(
                ok(&grant, &[], &none, &flow(alice(), dst, proto)),
                want,
                "{dst} {proto}"
            );
        }
        assert_eq!(
            denial(
                &grant,
                &[],
                &none,
                &flow(alice(), "10.1.1.1:23", Proto::Tcp)
            ),
            "port/proto"
        );
        // A range covers privileged ports: a flow only dials out (crs-0q7l).
        assert!(ok(
            &["10.0.0.0/8:1-65535"],
            &[],
            &none,
            &flow(alice(), "10.1.1.1:443", Proto::Tcp)
        ));
        // Each rule is its own match: the port of one rule does not widen another.
        let mixed = ["10.0.0.0/8:22", "10.1.0.0/16:443"];
        assert!(!ok(
            &mixed,
            &[],
            &none,
            &flow(alice(), "10.2.0.1:443", Proto::Tcp)
        ));
        assert!(ok(
            &mixed,
            &[],
            &none,
            &flow(alice(), "10.1.0.1:443", Proto::Tcp)
        ));
        let _ = net("10.0.0.0/8");
    }
}
