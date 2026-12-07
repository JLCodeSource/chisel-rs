//! Decision 0011 §3: the `mappings` permission of a key identity, its grammar and how a
//! requested mapping is checked against it.

use std::io;
use std::net::IpAddr;
use std::time::Duration;

use chisel_core::mappings::{MappingPolicy, Proto, parse_policy};
use chisel_core::policy::{Consumer, Lists};
use serde_json::json;

fn policy(v: serde_json::Value) -> MappingPolicy {
    parse_policy(&v).unwrap_or_else(|e| panic!("{v}: {e}"))
}

fn error(v: serde_json::Value) -> String {
    match parse_policy(&v) {
        Ok(p) => panic!("{v} parsed: {p:?}"),
        Err(e) => e,
    }
}

/// The example of 0011 §3.
fn alice() -> MappingPolicy {
    policy(json!({
        "max": 8,
        "forward": [
            {"to": "10.0.0.0/8", "ports": "22,443,8000-8099"},
            {"to": "db.internal", "ports": "5432"},
            {"to": "*.svc.example.com", "ports": "80,443", "proto": "tcp"}
        ],
        "reverse": [
            {"bind": "127.0.0.1", "ports": "20000-20999"},
            {"bind": "0.0.0.0", "ports": "8080", "proto": "tcp"}
        ]
    }))
}

fn ips(addrs: &[&str]) -> Vec<IpAddr> {
    addrs.iter().map(|a| a.parse().unwrap()).collect()
}

/// A resolver that answers `addrs` for any name.
fn resolves(addrs: &[&str]) -> impl FnOnce(&str) -> io::Result<Vec<IpAddr>> + use<> {
    let addrs = ips(addrs);
    move |_| Ok(addrs)
}

/// A resolver for checks that must not resolve at all.
fn never(name: &str) -> io::Result<Vec<IpAddr>> {
    panic!("resolved {name}")
}

// --- grammar --------------------------------------------------------------------------------

#[test]
fn the_0011_example_parses() {
    let p = alice();
    assert_eq!(p.max, 8);
    assert_eq!(p.rate, None);
    assert_eq!(p.forward.len(), 3);
    assert_eq!(p.reverse.len(), 2);
}

#[test]
fn max_is_required_and_between_1_and_256() {
    assert!(error(json!({})).contains("missing field `max`"));
    for max in [0, 257] {
        assert_eq!(
            error(json!({"max": max})),
            format!("max {max} is out of range (1 to 256)")
        );
    }
    assert_eq!(policy(json!({"max": 1})).max, 1);
    assert_eq!(policy(json!({"max": 256})).max, 256);
}

#[test]
fn rules_are_optional_and_grant_nothing_when_absent() {
    let p = policy(json!({"max": 1}));
    assert!(p.forward.is_empty() && p.reverse.is_empty());
    assert!(
        p.check_reverse("127.0.0.1", 20000, Proto::Tcp, false)
            .is_err()
    );
    assert!(
        p.check_forward("10.0.0.1", 22, Proto::Tcp, false, never)
            .is_err()
    );
}

#[test]
fn unknown_fields_fail_at_every_level() {
    assert!(error(json!({"max": 1, "maximum": 2})).contains("unknown field `maximum`"));
    assert!(
        error(json!({"max": 1, "forward": [{"to": "10.0.0.0/8", "ports": "1", "port": "1"}]}))
            .contains("unknown field `port`")
    );
    assert!(
        error(json!({"max": 1, "reverse": [{"bind": "::1", "ports": "1", "to": "x"}]}))
            .contains("unknown field `to`")
    );
}

#[test]
fn rate_is_count_per_second_or_minute_with_a_burst_of_twice_the_count() {
    let r = policy(json!({"max": 1, "rate": "10/s"})).rate.unwrap();
    assert_eq!(
        (r.count, r.per, r.burst()),
        (10, Duration::from_secs(1), 20)
    );
    let r = policy(json!({"max": 1, "rate": "30/m"})).rate.unwrap();
    assert_eq!((r.count, r.per), (30, Duration::from_secs(60)));
    for bad in ["", "10", "0/s", "10/h", "x/s", "-1/s", "10/S"] {
        assert_eq!(
            error(json!({"max": 1, "rate": bad})),
            format!("rate {bad:?} is not <count>/s or <count>/m")
        );
    }
}

#[test]
fn ports_are_a_list_of_ports_and_ranges_from_1_to_65535() {
    let ok = |ports: &str| policy(json!({"max": 1, "reverse": [{"bind": "::1", "ports": ports}]}));
    ok("1");
    ok("65535");
    ok("22,443,8000-8099");
    ok("1-65535");
    ok("80-80");
    for bad in [
        "", "0", "65536", "0-10", "10-5", "1,", ",1", "1-", "-1", "a", "1 , 2", "1-2-3",
    ] {
        assert_eq!(
            error(json!({"max": 1, "reverse": [{"bind": "::1", "ports": bad}]})),
            format!(
                "reverse rule 1: ports {bad:?}: expected ports and ranges from 1 to 65535, such as 22,8000-8099"
            )
        );
    }
}

#[test]
fn proto_is_tcp_or_udp() {
    for proto in ["tcp", "udp"] {
        policy(json!({"max": 1, "reverse": [{"bind": "::1", "ports": "1", "proto": proto}]}));
    }
    assert_eq!(
        error(json!({"max": 1, "forward": [{"to": "a.b", "ports": "1", "proto": "sctp"}]})),
        "forward rule 1: proto \"sctp\": expected tcp or udp"
    );
}

#[test]
fn conns_is_a_positive_count() {
    let p = policy(json!({"max": 1, "forward": [{"to": "a.b", "ports": "1", "conns": 5}]}));
    assert_eq!(p.forward[0].conns, Some(5));
    assert!(
        error(json!({"max": 1, "forward": [{"to": "a.b", "ports": "1", "conns": 0}]}))
            .contains("conns")
    );
}

#[test]
fn forward_targets_are_cidrs_addresses_names_or_one_label_wildcards() {
    for to in [
        "10.0.0.0/8",
        "fd00::/8",
        "10.1.2.3/32",
        "::1/128",
        "10.1.2.3",
        "fd00::1",
        "db.internal",
        "localhost",
        "*.svc.example.com",
        "DB.Internal",
    ] {
        policy(json!({"max": 1, "forward": [{"to": to, "ports": "1"}]}));
    }
    for bad in [
        "",
        "10.0.0.0/33",
        "fd00::/129",
        "10.0.0.1/8",
        "10.0.0.0/x",
        "*",
        "*.",
        "a.*.b",
        "**.b",
        "*.*.b",
        "a b",
        "user@host",
        "http://host",
    ] {
        let e = error(json!({"max": 1, "forward": [{"to": bad, "ports": "1"}]}));
        assert!(
            e.starts_with(&format!("forward rule 1: to {bad:?}: ")),
            "{bad}: {e}"
        );
    }
}

#[test]
fn reverse_binds_are_exact_addresses() {
    for bind in ["127.0.0.1", "::1", "0.0.0.0", "::", "192.168.1.5"] {
        policy(json!({"max": 1, "reverse": [{"bind": bind, "ports": "1"}]}));
    }
    for bad in ["localhost", "10.0.0.0/8", "", "*"] {
        assert_eq!(
            error(json!({"max": 1, "reverse": [{"bind": bad, "ports": "1"}]})),
            format!("reverse rule 1: bind {bad:?}: expected an IP address such as 127.0.0.1")
        );
    }
}

#[test]
fn rule_numbers_count_from_one() {
    let e = error(json!({"max": 1, "forward": [
        {"to": "a.b", "ports": "1"},
        {"to": "a.b", "ports": "0"}
    ]}));
    assert!(e.starts_with("forward rule 2: ports"), "{e}");
}

// --- reverse matching -----------------------------------------------------------------------

#[test]
fn a_reverse_bind_must_match_a_rule_exactly() {
    let p = alice();
    assert_eq!(
        p.check_reverse("127.0.0.1", 20000, Proto::Tcp, false),
        Ok(())
    );
    assert_eq!(
        p.check_reverse("127.0.0.1", 20999, Proto::Udp, false),
        Ok(())
    );
    assert_eq!(p.check_reverse("0.0.0.0", 8080, Proto::Tcp, false), Ok(()));
    for (bind, port, proto, text) in [
        (
            "127.0.0.1",
            21000,
            Proto::Tcp,
            "reverse bind 127.0.0.1:21000 not allowed",
        ),
        (
            "0.0.0.0",
            20080,
            Proto::Tcp,
            "reverse bind 0.0.0.0:20080 not allowed",
        ),
        (
            "0.0.0.0",
            8080,
            Proto::Udp,
            "reverse bind 0.0.0.0:8080/udp not allowed",
        ),
        (
            "127.0.0.2",
            20000,
            Proto::Tcp,
            "reverse bind 127.0.0.2:20000 not allowed",
        ),
        (
            "localhost",
            20000,
            Proto::Tcp,
            "reverse bind localhost:20000 not allowed",
        ),
        (
            "::1",
            20000,
            Proto::Tcp,
            "reverse bind [::1]:20000 not allowed",
        ),
    ] {
        let denied = p.check_reverse(bind, port, proto, false).unwrap_err();
        assert_eq!(denied.to_string(), text);
    }
}

#[test]
fn the_wildcard_binds_must_be_listed_to_be_allowed() {
    let p = policy(json!({"max": 1, "reverse": [{"bind": "::", "ports": "9000"}]}));
    assert!(p.check_reverse("::", 9000, Proto::Tcp, false).is_ok());
    assert!(p.check_reverse("0.0.0.0", 9000, Proto::Tcp, false).is_err());
    assert!(p.check_reverse("::1", 9000, Proto::Tcp, false).is_err());
}

#[test]
fn port_0_is_never_allowed() {
    let p = policy(json!({"max": 1, "reverse": [{"bind": "::1", "ports": "1-65535"}]}));
    assert!(p.check_reverse("::1", 0, Proto::Tcp, true).is_err());
}

// --- privileged ports -----------------------------------------------------------------------

/// 0011 §3: a privileged port matches only when the rule lists it on its own or in a range
/// that lies wholly below 1024, unless the server allows privileged ports.
#[test]
fn privileged_ports_need_an_explicit_listing() {
    let p = policy(json!({"max": 1, "reverse": [
        {"bind": "127.0.0.1", "ports": "1-65535"},
        {"bind": "127.0.0.2", "ports": "80,443"},
        {"bind": "127.0.0.3", "ports": "1-1023"},
        {"bind": "127.0.0.4", "ports": "1000-2000"}
    ]}));
    let ok = |bind, port, allow| p.check_reverse(bind, port, Proto::Tcp, allow).is_ok();
    assert!(
        !ok("127.0.0.1", 80, false),
        "1-65535 excludes privileged ports"
    );
    assert!(ok("127.0.0.1", 1024, false));
    assert!(ok("127.0.0.1", 80, true), "unless the server allows them");
    assert!(ok("127.0.0.2", 80, false), "listed by number");
    assert!(ok("127.0.0.3", 22, false), "in a range wholly below 1024");
    assert!(
        !ok("127.0.0.4", 1000, false),
        "a range crossing 1024 lists only its upper part"
    );
    assert!(ok("127.0.0.4", 1024, false));
}

// --- forward matching -----------------------------------------------------------------------

#[test]
fn a_forward_address_must_be_in_a_cidr_rule() {
    let p = alice();
    assert_eq!(
        p.check_forward("10.9.9.9", 22, Proto::Tcp, false, never),
        Ok(ips(&["10.9.9.9"]))
    );
    assert_eq!(
        p.check_forward("10.9.9.9", 8050, Proto::Udp, false, never),
        Ok(ips(&["10.9.9.9"]))
    );
    let denied = p.check_forward("10.9.9.9", 5432, Proto::Tcp, false, never);
    assert_eq!(
        denied.unwrap_err().to_string(),
        "forward 10.9.9.9:5432 not allowed"
    );
    let denied = p.check_forward("11.0.0.1", 22, Proto::Tcp, false, never);
    assert_eq!(
        denied.unwrap_err().to_string(),
        "forward 11.0.0.1:22 not allowed"
    );
}

#[test]
fn ipv6_cidrs_match_ipv6_addresses_only() {
    let p = policy(json!({"max": 1, "forward": [
        {"to": "fd00::/8", "ports": "1024"},
        {"to": "10.0.0.0/8", "ports": "1024"}
    ]}));
    assert!(
        p.check_forward("fd12::1", 1024, Proto::Tcp, false, never)
            .is_ok()
    );
    assert!(
        p.check_forward("fe00::1", 1024, Proto::Tcp, false, never)
            .is_err()
    );
    let denied = p.check_forward("::ffff:10.0.0.1", 1024, Proto::Tcp, false, never);
    assert_eq!(
        denied.unwrap_err().to_string(),
        "forward [::ffff:10.0.0.1]:1024 not allowed"
    );
}

/// 0011 §3: a name under a CIDR rule is resolved once and each address checked; the
/// allowed ones, in the resolver's order, are what the server dials, so a dual-stack name
/// keeps working without a disallowed address ever being reached. None allowed is denied.
#[test]
fn a_name_is_resolved_once_and_only_its_allowed_addresses_kept() {
    let p = alice();
    let check =
        |addrs: &[&str]| p.check_forward("app.corp", 443, Proto::Tcp, false, resolves(addrs));
    assert_eq!(
        check(&["10.1.1.1", "10.2.2.2"]),
        Ok(ips(&["10.1.1.1", "10.2.2.2"]))
    );
    assert_eq!(
        check(&["8.8.8.8", "10.2.2.2", "::1", "10.1.1.1"]),
        Ok(ips(&["10.2.2.2", "10.1.1.1"])),
        "the disallowed addresses are dropped, the order kept"
    );
    assert_eq!(
        check(&["8.8.8.8", "1.1.1.1"]).unwrap_err().to_string(),
        "forward app.corp:443 (8.8.8.8) not allowed",
        "none allowed: the first address is named"
    );
}

#[test]
fn a_name_that_does_not_resolve_is_denied() {
    let p = alice();
    let failing = |_: &str| -> io::Result<Vec<IpAddr>> { Err(io::Error::other("no such host")) };
    let denied = p.check_forward("nowhere.corp", 22, Proto::Tcp, false, failing);
    assert_eq!(
        denied.unwrap_err().to_string(),
        "forward nowhere.corp:22 not allowed: cannot resolve: no such host"
    );
    let denied = p.check_forward("nowhere.corp", 22, Proto::Tcp, false, resolves(&[]));
    assert_eq!(
        denied.unwrap_err().to_string(),
        "forward nowhere.corp:22 not allowed: cannot resolve: no addresses"
    );
}

#[test]
fn a_name_rule_matches_its_name_case_insensitively() {
    let p = alice();
    let dial = p.check_forward(
        "DB.internal",
        5432,
        Proto::Udp,
        false,
        resolves(&["192.0.2.7"]),
    );
    assert_eq!(dial, Ok(ips(&["192.0.2.7"])));
    assert!(
        p.check_forward(
            "db.internal",
            5433,
            Proto::Tcp,
            false,
            resolves(&["192.0.2.7"])
        )
        .is_err()
    );
    assert!(
        p.check_forward(
            "db.internal.evil",
            5432,
            Proto::Tcp,
            false,
            resolves(&["192.0.2.7"])
        )
        .is_err()
    );
}

/// The wildcard stands for exactly one label.
#[test]
fn a_wildcard_matches_one_label() {
    let p = alice();
    let ok = |host| {
        p.check_forward(host, 443, Proto::Tcp, false, resolves(&["192.0.2.8"]))
            .is_ok()
    };
    assert!(ok("a.svc.example.com"));
    assert!(ok("A.SVC.example.com"));
    assert!(!ok("svc.example.com"));
    assert!(!ok("a.b.svc.example.com"));
    assert!(!ok("asvc.example.com"));
    assert!(
        p.check_forward(
            "a.svc.example.com",
            443,
            Proto::Udp,
            false,
            resolves(&["192.0.2.8"])
        )
        .is_err(),
        "the rule is tcp only"
    );
}

/// Review answer 3 on 0011: a name rule refuses loopback, link-local and unspecified
/// addresses (cloud metadata included); only a CIDR rule that names them allows them.
#[test]
fn a_name_rule_refuses_internal_addresses() {
    let p = alice();
    for internal in [
        "127.0.0.1",
        "127.9.9.9",
        "169.254.169.254",
        "0.0.0.0",
        "::1",
        "fe80::1",
        "::",
        "::ffff:127.0.0.1",
        "::ffff:169.254.169.254",
    ] {
        let denied = p.check_forward(
            "db.internal",
            5432,
            Proto::Tcp,
            false,
            resolves(&[internal]),
        );
        let text = denied.unwrap_err().to_string();
        assert!(
            text.starts_with("forward db.internal:5432 ("),
            "{internal}: {text}"
        );
        assert!(text.ends_with(") not allowed"), "{internal}: {text}");
    }
    let named = policy(json!({"max": 1, "forward": [
        {"to": "db.internal", "ports": "5432"},
        {"to": "127.0.0.0/8", "ports": "5432"},
        {"to": "169.254.169.254", "ports": "80"}
    ]}));
    assert_eq!(
        named.check_forward(
            "db.internal",
            5432,
            Proto::Tcp,
            false,
            resolves(&["127.0.0.1"])
        ),
        Ok(ips(&["127.0.0.1"]))
    );
    assert!(
        named
            .check_forward("169.254.169.254", 80, Proto::Tcp, false, never)
            .is_ok()
    );
}

/// Review answer 3 on 0011 (crs-t6dx): loopback, link-local (cloud metadata at
/// 169.254.169.254) and unspecified addresses are reached only through a CIDR rule that
/// lies wholly within those blocks, so `0.0.0.0/0` or `::/0` does not reach them, whether
/// asked for by address or by a name resolving to one.
#[test]
fn a_broad_cidr_rule_does_not_reach_internal_addresses() {
    let everything = policy(json!({"max": 1, "forward": [
        {"to": "0.0.0.0/0", "ports": "1024-65535"},
        {"to": "::/0", "ports": "1024-65535"},
        {"to": "0.0.0.0/1", "ports": "8080"},
        {"to": "169.254.0.0/15", "ports": "8080"},
        {"to": "fe80::/9", "ports": "8080"}
    ]}));
    for internal in [
        "127.0.0.1",
        "127.9.9.9",
        "169.254.169.254",
        "0.0.0.0",
        "::1",
        "::",
        "fe80::1",
        "::ffff:127.0.0.1",
        "::ffff:169.254.169.254",
    ] {
        for port in [1024, 8080] {
            let literal = everything.check_forward(internal, port, Proto::Tcp, false, never);
            assert!(literal.is_err(), "{internal}:{port}: {literal:?}");
        }
        let named = everything.check_forward(
            "metadata.example",
            8080,
            Proto::Tcp,
            false,
            resolves(&[internal]),
        );
        assert!(named.is_err(), "metadata.example -> {internal}: {named:?}");
    }
    for public in [
        "8.8.8.8",
        "10.0.0.1",
        "169.255.0.1",
        "126.0.0.1",
        "2001:db8::1",
    ] {
        assert_eq!(
            everything.check_forward(public, 1024, Proto::Tcp, false, never),
            Ok(ips(&[public]))
        );
    }
    let exact = policy(json!({"max": 1, "forward": [
        {"to": "127.0.0.1/32", "ports": "8080"},
        {"to": "::1", "ports": "8080"},
        {"to": "169.254.169.254", "ports": "80"}
    ]}));
    assert_eq!(
        exact.check_forward("127.0.0.1", 8080, Proto::Tcp, false, never),
        Ok(ips(&["127.0.0.1"]))
    );
    assert_eq!(
        exact.check_forward("::1", 8080, Proto::Tcp, false, never),
        Ok(ips(&["::1"]))
    );
    assert!(
        exact
            .check_forward("169.254.169.254", 80, Proto::Tcp, false, never)
            .is_ok()
    );
    assert!(
        exact
            .check_forward("127.0.0.2", 8080, Proto::Tcp, false, never)
            .is_err()
    );
}

/// An address literal is never matched against a name rule.
#[test]
fn an_address_literal_is_checked_against_cidr_rules_only() {
    let p = policy(json!({"max": 1, "forward": [{"to": "*.example.com", "ports": "1024"}]}));
    assert!(
        p.check_forward("192.0.2.1", 1024, Proto::Tcp, false, never)
            .is_err()
    );
}

#[test]
fn forward_privileged_ports_follow_the_same_rule() {
    let p = policy(json!({"max": 1, "forward": [{"to": "10.0.0.0/8", "ports": "1-65535"}]}));
    assert!(
        p.check_forward("10.0.0.1", 22, Proto::Tcp, false, never)
            .is_err()
    );
    assert!(
        p.check_forward("10.0.0.1", 22, Proto::Tcp, true, never)
            .is_ok()
    );
}

// --- per-rule connection caps (0011 §7) -----------------------------------------------------

/// A mapping's connection cap is the smallest `conns` among the rules that allow it;
/// `None` (unlimited) when none of them sets one.
#[test]
fn a_mappings_connection_cap_comes_from_the_rules_that_allow_it() {
    let p = policy(json!({"max": 1,
        "reverse": [
            {"bind": "127.0.0.1", "ports": "20000-20999", "conns": 5},
            {"bind": "127.0.0.1", "ports": "20080", "conns": 2},
            {"bind": "::1", "ports": "20000"}
        ],
        "forward": [
            {"to": "10.0.0.0/8", "ports": "5432", "conns": 3},
            {"to": "db.internal", "ports": "5432"}
        ]
    }));
    assert_eq!(
        p.reverse_conns("127.0.0.1", 20001, Proto::Tcp, false),
        Some(5)
    );
    assert_eq!(
        p.reverse_conns("127.0.0.1", 20080, Proto::Tcp, false),
        Some(2)
    );
    assert_eq!(p.reverse_conns("::1", 20000, Proto::Tcp, false), None);
    let ten = ips(&["10.1.1.1"]);
    assert_eq!(
        p.forward_conns("10.1.1.1", &ten, 5432, Proto::Tcp, false),
        Some(3)
    );
    assert_eq!(
        p.forward_conns("db.internal", &ten, 5432, Proto::Tcp, false),
        Some(3)
    );
    let other = ips(&["192.0.2.1"]);
    assert_eq!(
        p.forward_conns("db.internal", &other, 5432, Proto::Tcp, false),
        None
    );
}

/// Review crs-wwxa.8: a v4-mapped destination is the IPv4 host, so a rule for IPv6 as a
/// whole (`::/0`) does not allow it; only a rule inside `::ffff:0:0/96` does.
#[test]
fn an_ipv6_rule_does_not_allow_ipv4_through_the_mapped_form() {
    let p = policy(json!({
        "max": 4,
        "forward": [
            {"to": "::ffff:10.0.0.0/104", "ports": "5432", "conns": 3},
            {"to": "::/0", "ports": "6000"}
        ],
        "reverse": []
    }));
    let allowed = p
        .check_forward("::ffff:10.1.1.1", 5432, Proto::Tcp, false, never)
        .unwrap();
    assert_eq!(
        p.forward_conns("::ffff:10.1.1.1", &allowed, 5432, Proto::Tcp, false),
        Some(3)
    );
    for host in ["::ffff:8.8.8.8", "::ffff:127.0.0.1", "64:ff9b::a9fe:a9fe"] {
        assert!(
            p.check_forward(host, 6000, Proto::Tcp, false, never)
                .is_err(),
            "{host}"
        );
    }
    assert!(
        p.check_forward("2001:db8::1", 6000, Proto::Tcp, false, never)
            .is_ok()
    );
}

// --- deny lists and the global lists (0013 §10) ----------------------------------------------

fn ci() -> Consumer<'static> {
    Consumer::Identity {
        name: "ci",
        address: None,
    }
}

fn lists(json: &str) -> Lists {
    serde_json::from_str(json).unwrap()
}

/// 0013 §10: `deny` sits beside `forward` and `reverse`, in the shared rule forms, and the
/// rest of the object is as it was.
#[test]
fn deny_is_an_optional_sibling_of_the_rules() {
    assert!(alice().deny.is_empty(), "the 0011 example has none");
    let p = policy(json!({
        "max": 1,
        "forward": [{"to": "10.0.0.0/8", "ports": "22"}],
        "deny": ["10.9.0.0/16", {"to": "10.2.0.0/16", "ports": "22", "proto": "tcp"}]
    }));
    assert_eq!(p.deny.len(), 2);
    assert_eq!(p.deny[0].to_string(), "10.9.0.0/16");
    assert_eq!(p.deny[1].to_string(), "10.2.0.0/16:22/tcp");
    let e = error(json!({"max": 1, "deny": ["10.0.0.0/33"]}));
    assert!(e.starts_with("deny rule 1: "), "{e}");
}

/// A deny wins over the forward rule that allows the destination, on each address the name
/// resolved to; what is left is all the server dials.
#[test]
fn a_deny_removes_the_addresses_it_covers_from_a_forward() {
    let p = policy(json!({
        "max": 1,
        "forward": [
            {"to": "10.0.0.0/8", "ports": "22,443"},
            {"to": "db.internal", "ports": "22"}
        ],
        "deny": ["10.9.0.0/16", "10.2.0.0/16:22"]
    }));
    let none = Lists::default();
    let screened = |addrs: &[&str], port, global: &Lists| {
        p.screen_forward(&ci(), global, "db.internal", &ips(addrs), port, Proto::Tcp)
            .map_err(|d| d.to_string())
    };
    assert_eq!(screened(&["10.1.0.1"], 22, &none), Ok(ips(&["10.1.0.1"])));
    assert_eq!(
        screened(&["10.9.0.1", "10.1.0.1"], 22, &none),
        Ok(ips(&["10.1.0.1"]))
    );
    assert_eq!(
        screened(&["10.9.0.1"], 22, &none),
        Err("forward 10.9.0.1:22 not allowed: deny[0]".into())
    );
    assert_eq!(
        screened(&["10.2.0.1"], 22, &none),
        Err("forward 10.2.0.1:22 not allowed: deny[1]".into())
    );
    assert_eq!(screened(&["10.2.0.1"], 443, &none), Ok(ips(&["10.2.0.1"])));
    assert_eq!(
        screened(&["10.1.0.1"], 22, &lists(r#"{"deny": ["10.1.0.0/16"]}"#)),
        Err("forward 10.1.0.1:22 not allowed: global deny[0]".into())
    );
}

/// The global allow list must also permit a forward's address; a reverse bind is checked
/// the same way, as an address and port.
#[test]
fn the_global_lists_screen_forwards_and_binds() {
    let p = alice();
    let global =
        lists(r#"{"allow": ["10.0.0.0/8:22", "127.0.0.1:20000-20099"], "deny": ["10.6.0.0/16"]}"#);
    assert_eq!(
        p.screen_forward(
            &ci(),
            &global,
            "db.internal",
            &ips(&["10.1.0.1"]),
            22,
            Proto::Tcp
        ),
        Ok(ips(&["10.1.0.1"]))
    );
    assert_eq!(
        p.screen_forward(
            &ci(),
            &global,
            "db.internal",
            &ips(&["10.1.0.1"]),
            443,
            Proto::Tcp
        )
        .map_err(|d| d.to_string()),
        Err("forward 10.1.0.1:443 not allowed: global allow list".into())
    );
    assert_eq!(
        p.screen_reverse(&ci(), &global, "127.0.0.1", 20080, Proto::Tcp),
        Ok(())
    );
    assert_eq!(
        p.screen_reverse(&ci(), &global, "127.0.0.1", 20500, Proto::Tcp)
            .map_err(|d| d.to_string()),
        Err("reverse bind 127.0.0.1:20500 not allowed: global allow list".into())
    );
    assert_eq!(
        p.screen_reverse(
            &ci(),
            &lists(r#"{"deny": ["ci -> 127.0.0.1:20000-20999/udp"]}"#),
            "127.0.0.1",
            20080,
            Proto::Udp
        )
        .map_err(|d| d.to_string()),
        Err("reverse bind 127.0.0.1:20080/udp not allowed: global deny[0]".into())
    );
}

/// No deny and no global list: a screen changes nothing, so every identities file written
/// before `deny` decides as it did.
#[test]
fn without_lists_a_screen_is_a_pass() {
    let p = alice();
    let none = Lists::default();
    assert_eq!(
        p.screen_forward(
            &ci(),
            &none,
            "db.internal",
            &ips(&["10.1.0.1", "127.0.0.1"]),
            22,
            Proto::Tcp
        ),
        Ok(ips(&["10.1.0.1", "127.0.0.1"]))
    );
    assert_eq!(
        p.screen_reverse(&ci(), &none, "127.0.0.1", 20080, Proto::Tcp),
        Ok(())
    );
}

// --- host-name deny rules and a source CIDR (crs-vsmm) ---------------------------------------

/// A mapping's deny list takes host names and `*.` wildcards as well as addresses, in the
/// compact and the object forms, and prints them back as written.
#[test]
fn deny_accepts_host_names_and_wildcards() {
    let p = policy(json!({
        "max": 1,
        "deny": ["db.internal", "ops -> *.corp.example:22/tcp", {"to": "*.Metrics.example"}]
    }));
    let shown: Vec<String> = p.deny.iter().map(ToString::to_string).collect();
    assert_eq!(
        shown,
        [
            "db.internal",
            "ops -> *.corp.example:22/tcp",
            "*.metrics.example"
        ]
    );
    for bad in ["a b.example", "*.", "10.1.2", "*.*.example"] {
        let e = error(json!({"max": 1, "deny": [bad]}));
        assert!(e.starts_with("deny rule 1: "), "{bad}: {e}");
    }
}

/// A host-name deny covers the forward by the name it asked for, whatever the name resolved
/// to, in either case, with ports and protocol as for an address rule; a wildcard is one label.
#[test]
fn a_host_name_deny_refuses_a_forward_by_the_name_asked_for() {
    let p = policy(json!({
        "max": 1,
        "forward": [{"to": "*.example.com", "ports": "22,443"}, {"to": "10.0.0.0/8", "ports": "22"}],
        "deny": ["db.example.com", "*.corp.example.com:22"]
    }));
    let none = Lists::default();
    let screened = |host: &str, port, global: &Lists| {
        p.screen_forward(
            &ci(),
            global,
            host,
            &ips(&["93.184.216.34"]),
            port,
            Proto::Tcp,
        )
        .map_err(|d| d.to_string())
    };
    let denied = |n: usize| Err(format!("forward 93.184.216.34:22 not allowed: deny[{n}]"));
    assert_eq!(screened("db.example.com", 22, &none), denied(0));
    assert_eq!(screened("DB.Example.COM", 22, &none), denied(0), "case");
    assert_eq!(screened("a.corp.example.com", 22, &none), denied(1));
    assert!(
        screened("a.corp.example.com", 443, &none).is_ok(),
        "the port"
    );
    assert!(
        screened("corp.example.com", 22, &none).is_ok(),
        "not the bare suffix"
    );
    assert!(
        screened("a.b.corp.example.com", 22, &none).is_ok(),
        "one label"
    );
    assert!(screened("web.example.com", 22, &none).is_ok());
    // An address written as the host is not a name: a host rule never covers it.
    assert!(
        p.screen_forward(
            &ci(),
            &none,
            "10.1.0.1",
            &ips(&["10.1.0.1"]),
            22,
            Proto::Tcp
        )
        .is_ok()
    );
    assert_eq!(
        screened(
            "web.example.com",
            22,
            &lists(r#"{"deny": ["web.example.com"]}"#)
        ),
        Err("forward 93.184.216.34:22 not allowed: global deny[0]".into())
    );
}

/// A source CIDR in a deny rule is matched against the consumer's pool address, as the
/// VPN's is; a mapping consumer with no pool address matches no source CIDR.
#[test]
fn a_source_cidr_matches_the_consumers_pool_address() {
    let p = policy(json!({
        "max": 1,
        "forward": [{"to": "10.0.0.0/8", "ports": "22"}],
        "deny": ["100.70.0.0/16 -> 10.9.0.0/16"]
    }));
    let at = |address: Option<&str>| Consumer::Identity {
        name: "ci",
        address: address.map(|a| a.parse().unwrap()),
    };
    let screened = |address| {
        p.screen_forward(
            &at(address),
            &Lists::default(),
            "10.9.0.1",
            &ips(&["10.9.0.1"]),
            22,
            Proto::Tcp,
        )
        .map_err(|d| d.to_string())
    };
    assert_eq!(
        screened(Some("100.70.1.2")),
        Err("forward 10.9.0.1:22 not allowed: deny[0]".into())
    );
    assert!(screened(Some("100.71.1.2")).is_ok());
    assert!(screened(None).is_ok());
}
