//! Decision 0011 §2, §4, §7: the `mappings` capability and its wire messages, shared by the
//! server and (in step 3) the client.

use std::time::{Duration, Instant};

use chisel_core::mappings::wire::{
    AddReply, AddRequest, CAPABILITY, Code, ConnOpen, Limits, ListReply, Listed, MAX_PAYLOAD,
    Refusal, RemoveReply, RemoveRequest, TokenBucket, parse_request, validate_id, wire_name,
};
use chisel_core::mappings::{Rate, parse_policy};

#[test]
fn the_capability_is_mappings_version_1_with_wire_names() {
    assert_eq!(CAPABILITY.name, "mappings");
    assert_eq!(CAPABILITY.versions, &[1]);
    const { assert!(CAPABILITY.wire_names) };
}

#[test]
fn wire_names_carry_the_runtime_domain() {
    assert_eq!(
        wire_name("mapping-add", "jlcodesource.github.io"),
        "mapping-add@jlcodesource.github.io"
    );
}

#[test]
fn the_answer_data_is_the_identitys_limits() {
    let policy = parse_policy(&serde_json::json!({"max": 10, "rate": "5/m"})).unwrap();
    assert_eq!(
        serde_json::to_value(Limits::of(&policy)).unwrap(),
        serde_json::json!({"Max": 10, "Rate": "5/m"})
    );
    let default = parse_policy(&serde_json::json!({"max": 3})).unwrap();
    assert_eq!(
        serde_json::to_value(Limits::of(&default)).unwrap(),
        serde_json::json!({"Max": 3, "Rate": "10/s"}),
        "0011 §7's default rate"
    );
}

#[test]
fn requests_and_replies_use_0011s_shapes() {
    let add: AddRequest = parse_request(
        br#"{"Id":"web","Remote":"R:127.0.0.1:20080:localhost:3000","Replace":false}"#,
    )
    .unwrap();
    assert_eq!(
        (add.id.as_str(), add.remote.as_str(), add.replace),
        ("web", "R:127.0.0.1:20080:localhost:3000", false)
    );
    let add: AddRequest = parse_request(br#"{"Id":"web","Remote":"3000"}"#).unwrap();
    assert!(!add.replace, "Replace defaults to false");
    let remove: RemoveRequest = parse_request(br#"{"Id":"web","Drain":"0s"}"#).unwrap();
    assert_eq!(remove.drain, Some("0s".into()));
    let remove: RemoveRequest = parse_request(br#"{"Id":"web"}"#).unwrap();
    assert_eq!(remove.drain, None);
    assert_eq!(
        serde_json::to_string(&AddReply {
            id: "web".into(),
            bound: Some("127.0.0.1:20080".into())
        })
        .unwrap(),
        r#"{"Id":"web","Bound":"127.0.0.1:20080"}"#
    );
    assert_eq!(
        serde_json::to_string(&AddReply {
            id: "web".into(),
            bound: None
        })
        .unwrap(),
        r#"{"Id":"web"}"#
    );
    assert_eq!(
        serde_json::to_string(&RemoveReply {
            id: "web".into(),
            closed: 3,
            draining: 0
        })
        .unwrap(),
        r#"{"Id":"web","Closed":3}"#
    );
    assert_eq!(
        serde_json::to_string(&RemoveReply {
            id: "web".into(),
            closed: 0,
            draining: 2
        })
        .unwrap(),
        r#"{"Id":"web","Closed":0,"Draining":2}"#
    );
    let old: RemoveReply = serde_json::from_str(r#"{"Id":"web","Closed":3}"#).unwrap();
    assert_eq!(old.draining, 0, "an older server's reply has no Draining");
    assert_eq!(
        serde_json::to_string(&ListReply {
            mappings: vec![Listed {
                id: "web".into(),
                remote: "R:127.0.0.1:20080:localhost:3000".into(),
                conns: 2,
                since: "2026-12-05T10:00:00Z".into(),
            }]
        })
        .unwrap(),
        r#"{"Mappings":[{"Id":"web","Remote":"R:127.0.0.1:20080:localhost:3000","Conns":2,"Since":"2026-12-05T10:00:00Z"}]}"#
    );
    let open: ConnOpen = parse_request(br#"{"Id":"web"}"#).unwrap();
    assert_eq!(open.id, "web");
}

#[test]
fn a_refusal_carries_a_code_and_text() {
    let refusal = Refusal::new(
        Code::Denied,
        "reverse bind 0.0.0.0:8080 not allowed for alice",
    );
    assert_eq!(
        refusal.encode(),
        br#"{"Code":"denied","Text":"reverse bind 0.0.0.0:8080 not allowed for alice"}"#
    );
    let codes: Vec<&str> = [
        Code::Denied,
        Code::Duplicate,
        Code::NotFound,
        Code::Limit,
        Code::Rate,
        Code::Invalid,
        Code::BindFailed,
        Code::Unsupported,
    ]
    .iter()
    .map(|c| c.as_str())
    .collect();
    assert_eq!(
        codes,
        [
            "denied",
            "duplicate",
            "not-found",
            "limit",
            "rate",
            "invalid",
            "bind-failed",
            "unsupported"
        ]
    );
}

#[test]
fn a_bad_request_is_invalid() {
    for payload in [
        &b"not json"[..],
        br#"{"Id":"web"}"#,
        br#"{"Id":"web","Remote":"3000","Other":1}"#,
        br#"{"Id":1,"Remote":"3000"}"#,
    ] {
        let refusal = parse_request::<AddRequest>(payload).unwrap_err();
        assert_eq!(
            refusal.code,
            Code::Invalid,
            "{}",
            String::from_utf8_lossy(payload)
        );
    }
    let big = vec![b' '; MAX_PAYLOAD + 1];
    let refusal = parse_request::<AddRequest>(&big).unwrap_err();
    assert_eq!(refusal.code, Code::Invalid);
    assert_eq!(refusal.text, "request payload over 4096 bytes");
    assert_eq!(MAX_PAYLOAD, 4096);
}

#[test]
fn ids_are_1_to_64_safe_characters() {
    for ok in ["web", "a", "A.b_c-9", &"x".repeat(64)] {
        assert_eq!(validate_id(ok), Ok(()), "{ok}");
    }
    for bad in ["", "a b", "a/b", "é", "a@b", &"x".repeat(65)] {
        assert_eq!(validate_id(bad).unwrap_err().code, Code::Invalid, "{bad:?}");
    }
}

#[test]
fn rate_displays_as_written() {
    let rate = |count, secs| Rate {
        count,
        per: Duration::from_secs(secs),
    };
    assert_eq!(rate(10, 1).to_string(), "10/s");
    assert_eq!(rate(30, 60).to_string(), "30/m");
}

/// §7: a token bucket that starts full at its burst and refills at its rate.
#[test]
fn the_token_bucket_allows_a_burst_then_the_rate() {
    let start = Instant::now();
    let mut bucket = TokenBucket::new(
        Rate {
            count: 10,
            per: Duration::from_secs(1),
        },
        start,
    );
    for i in 0..20 {
        assert!(bucket.take(start), "burst token {i}");
    }
    assert!(!bucket.take(start), "the burst is 20");
    assert!(
        !bucket.take(start + Duration::from_millis(50)),
        "half a token"
    );
    assert!(
        bucket.take(start + Duration::from_millis(100)),
        "one token per 100ms"
    );
    assert!(!bucket.take(start + Duration::from_millis(100)));
    assert!(bucket.take(start + Duration::from_secs(60)));
    for _ in 0..19 {
        assert!(bucket.take(start + Duration::from_secs(60)));
    }
    assert!(
        !bucket.take(start + Duration::from_secs(60)),
        "refills to the burst, not beyond"
    );
}
