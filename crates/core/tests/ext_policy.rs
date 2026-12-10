//! The evaluator of the extension API (decision 0016 §7; crs-h5u7): `chisel_rs::ext::policy`,
//! the same order as 0013 §10, over types of its own.
#![cfg(feature = "ext")]

use std::net::SocketAddr;

use chisel_core::ext::policy::{
    Consumer, Denial, Flow, Lists, Proto, Rule, evaluate, parse_lists,
};

fn addr(s: &str) -> SocketAddr {
    s.parse().unwrap()
}

fn alice() -> Consumer<'static> {
    Consumer::Identity {
        name: "alice",
        address: None,
    }
}

fn lists(json: &str) -> Lists {
    parse_lists(json).unwrap()
}

fn tcp(dst: &str) -> Flow<'static> {
    Flow::new(alice(), addr(dst), Proto::Tcp)
}

#[test]
fn a_grant_allows_what_its_rules_name_and_nothing_else() {
    let grant = lists(r#"{"allow":["10.1.0.0/16:80/tcp"]}"#);
    let global = Lists::default();
    assert_eq!(evaluate(&grant, &global, &tcp("10.1.2.3:80")), Ok(()));
    assert_eq!(
        evaluate(&grant, &global, &tcp("10.1.2.3:81")),
        Err(Denial::PortProto)
    );
    assert_eq!(
        evaluate(&grant, &global, &tcp("10.2.0.1:80")),
        Err(Denial::NoAllowRule)
    );
    // No allow rule at all is no grant: deny by default.
    assert_eq!(
        evaluate(&Lists::default(), &global, &tcp("10.1.2.3:80")),
        Err(Denial::NoAllowRule)
    );
}

#[test]
fn deny_rules_and_the_global_allow_list_tighten_a_grant() {
    let grant = lists(r#"{"allow":["*"],"deny":["10.9.0.0/16"]}"#);
    let global = lists(r#"{"allow":["10.0.0.0/8"],"deny":["10.8.0.0/16"]}"#);
    let at = |dst| evaluate(&grant, &global, &tcp(dst));
    assert_eq!(
        at("10.8.0.1:1"),
        Err(Denial::Deny {
            global: true,
            index: 0
        })
    );
    assert_eq!(
        at("10.9.0.1:1"),
        Err(Denial::Deny {
            global: false,
            index: 0
        })
    );
    assert_eq!(at("192.168.0.1:1"), Err(Denial::GlobalAllow));
    // `*` never reaches an internal address.
    assert_eq!(at("127.0.0.1:1"), Err(Denial::InternalAddress));
    assert_eq!(at("10.1.0.1:1"), Ok(()));
}

#[test]
fn a_host_name_rule_covers_a_flow_that_asked_for_the_name() {
    let grant = lists(r#"{"allow":["db.example.com:5432"]}"#);
    let flow = tcp("203.0.113.5:5432");
    assert!(evaluate(&grant, &Lists::default(), &flow).is_err());
    let named = flow.with_host("db.example.com");
    assert_eq!(evaluate(&grant, &Lists::default(), &named), Ok(()));
}

#[test]
fn rules_and_lists_are_read_in_the_compact_form_and_denials_say_why() {
    let rule: Rule = "alice -> 10.0.0.0/8:22/tcp".parse().unwrap();
    assert_eq!(rule.to_string(), "alice -> 10.0.0.0/8:22/tcp");
    assert!("10.0.0.0/8:99999".parse::<Rule>().is_err());
    let built = Lists::new(Some(vec![rule.clone()]), Vec::new());
    assert_eq!(built, lists(r#"{"allow":["alice -> 10.0.0.0/8:22/tcp"]}"#));
    let embedded: Vec<Rule> = serde_json::from_str(r#"["alice -> 10.0.0.0/8:22/tcp"]"#).unwrap();
    assert_eq!(embedded, [rule]);
    assert!(parse_lists(r#"{"alow":[]}"#).is_err());
    assert_eq!(Denial::NoAllowRule.to_string(), "no allow rule");
}
