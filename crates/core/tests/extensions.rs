//! Decision 0005 §2 and §4: the capability offer, the answer, version selection, reading the
//! answer, and the wire-name domain. No extension exists yet, so these use stand-in
//! capabilities: `auth` needs no wire names, `tun` does.

use chisel_core::config::Config;
use chisel_core::extensions::{
    Answer, Capability, Extensions, Offer, Outcome, read_answer, validate_domain,
};
use chisel_core::identities::{CAPABILITY as IDENTITY, IdentityData};
use chisel_core::remote::decode_remote;

const AUTH: Capability = Capability {
    name: "auth",
    versions: &[1, 2],
    wire_names: false,
};
const TUN: Capability = Capability {
    name: "tun",
    versions: &[1],
    wire_names: true,
};
const DOMAIN: &str = "jlcodesource.github.io";

fn config(offer: Option<&Offer>) -> String {
    Config {
        version: "v".into(),
        remotes: vec![decode_remote("3000").unwrap()],
    }
    .encode_with(offer)
}

/// §5: without an offer the encoder emits exactly Go's bytes (`fixtures/config.json`).
#[test]
fn without_an_offer_the_config_is_gos_bytes() {
    let go = r#"{"Version":"v","Remotes":[{"LocalHost":"0.0.0.0","LocalPort":"3000","LocalProto":"tcp","RemoteHost":"127.0.0.1","RemotePort":"3000","RemoteProto":"tcp","Socks":false,"UDPSocks":false,"Reverse":false,"Stdio":false}]}"#;
    assert_eq!(config(None), go);
    let plain = Config {
        version: "v".into(),
        remotes: vec![decode_remote("3000").unwrap()],
    };
    assert_eq!(plain.encode(), go);
}

/// §2: the offer is one more top-level key after Go's, which a Go server ignores.
#[test]
fn the_offer_is_one_key_after_gos() {
    let offer = Offer::of(&[AUTH, TUN]);
    let json = config(Some(&offer));
    let go = config(None);
    assert_eq!(
        json,
        format!(
            "{},\"ChiselRsExtensions\":{{\"V\":1,\"Offer\":{{\"auth\":[1,2],\"tun\":[1]}}}}}}",
            &go[..go.len() - 1]
        )
    );
    // Go's decoder (and ours) still reads the config.
    assert_eq!(Config::decode(json.as_bytes()).unwrap().version, "v");
    assert_eq!(Offer::from_config(json.as_bytes()), Some(offer));
}

#[test]
fn a_config_without_or_with_a_broken_offer_has_none() {
    assert_eq!(Offer::from_config(config(None).as_bytes()), None);
    assert_eq!(
        Offer::from_config(br#"{"Version":"v","ChiselRsExtensions":{"V":"x"}}"#),
        None
    );
    assert_eq!(Offer::from_config(b"not json"), None);
}

/// §4: the highest common version per name; names only one side knows are left out.
#[test]
fn the_server_selects_the_highest_common_version() {
    let offer: Offer =
        serde_json::from_str(r#"{"V":1,"Offer":{"auth":[1,2,3],"new":[1],"tun":[2]}}"#).unwrap();
    let answer = Answer::select(&offer, &[AUTH, TUN], Some(DOMAIN));
    assert_eq!(
        answer.encode(),
        br#"{"ChiselRsExtensions":{"V":1,"Accept":{"auth":2},"Domain":"jlcodesource.github.io"}}"#
    );
}

/// §4: a server without a domain accepts no extension that needs wire names, and sends none.
#[test]
fn without_a_domain_the_server_accepts_no_wire_name_extension() {
    let offer = Offer::of(&[AUTH, TUN]);
    let answer = Answer::select(&offer, &[AUTH, TUN], None);
    assert_eq!(
        answer.encode(),
        br#"{"ChiselRsExtensions":{"V":1,"Accept":{"auth":2}}}"#
    );
    let with = Answer::select(&offer, &[AUTH, TUN], Some(DOMAIN));
    assert_eq!(
        with.encode(),
        br#"{"ChiselRsExtensions":{"V":1,"Accept":{"auth":2,"tun":1},"Domain":"jlcodesource.github.io"}}"#
    );
}

fn agreed(outcome: Outcome) -> Extensions {
    match outcome {
        Outcome::Agreed(e) => e,
        other => panic!("not agreed: {other:?}"),
    }
}

/// §2: an empty payload is a server that did not negotiate (Go, or chisel-rs without
/// `--extended`).
#[test]
fn an_empty_answer_is_not_negotiated() {
    let offer = Offer::of(&[AUTH]);
    assert_eq!(
        read_answer(b"", &offer, &[AUTH], None),
        Outcome::NotNegotiated
    );
}

#[test]
fn an_answer_is_read_against_the_offer() {
    let offer = Offer::of(&[AUTH, TUN]);
    let e = agreed(read_answer(
        br#"{"ChiselRsExtensions":{"V":1,"Accept":{"auth":2,"tun":1},"Domain":"jlcodesource.github.io"}}"#,
        &offer,
        &[AUTH, TUN],
        None,
    ));
    assert_eq!(e.version("auth"), Some(2));
    assert_eq!(e.version("tun"), Some(1));
    assert_eq!(e.version("vpn"), None);
    assert_eq!(e.domain(), Some(DOMAIN));
    assert_eq!(e.to_string(), "auth/2, tun/1");
    let none = agreed(read_answer(
        br#"{"ChiselRsExtensions":{"V":1,"Accept":{}}}"#,
        &offer,
        &[AUTH, TUN],
        None,
    ));
    assert!(none.is_empty() && none.domain().is_none());
}

/// §2: a buggy peer must never switch on half of an extension: anything off is malformed.
#[test]
fn a_malformed_answer_is_refused_whole() {
    let offer = Offer::of(&[AUTH, TUN]);
    for payload in [
        &b"not json"[..],
        br#"{"Other":1}"#,
        br#"{"ChiselRsExtensions":{"V":2,"Accept":{}}}"#,
        br#"{"ChiselRsExtensions":{"V":1,"Accept":{"vpn":1}}}"#,
        br#"{"ChiselRsExtensions":{"V":1,"Accept":{"auth":3}}}"#,
        br#"{"ChiselRsExtensions":{"V":1,"Accept":{"tun":1}}}"#,
        br#"{"ChiselRsExtensions":{"V":1,"Accept":{},"Domain":"a@b"}}"#,
        br#"{"ChiselRsExtensions":{"V":1,"Accept":"auth"}}"#,
    ] {
        assert_eq!(
            read_answer(payload, &offer, &[AUTH, TUN], None),
            Outcome::Malformed,
            "{}",
            String::from_utf8_lossy(payload)
        );
    }
}

/// §4: the client uses the server's domain; one it pinned must match, or the extensions
/// that need wire names are dropped.
#[test]
fn a_pinned_domain_must_match_the_servers() {
    let offer = Offer::of(&[AUTH, TUN]);
    let answer = br#"{"ChiselRsExtensions":{"V":1,"Accept":{"auth":2,"tun":1},"Domain":"jlcodesource.github.io"}}"#;
    let same = agreed(read_answer(answer, &offer, &[AUTH, TUN], Some(DOMAIN)));
    assert_eq!(same.version("tun"), Some(1));
    assert_eq!(same.domain(), Some(DOMAIN));
    match read_answer(answer, &offer, &[AUTH, TUN], Some("example.org")) {
        Outcome::DomainMismatch {
            extensions,
            answered,
        } => {
            assert_eq!(answered.as_deref(), Some(DOMAIN));
            assert_eq!(extensions.to_string(), "auth/2");
            assert_eq!(extensions.domain(), None);
        }
        other => panic!("{other:?}"),
    }
    let no_domain = br#"{"ChiselRsExtensions":{"V":1,"Accept":{"auth":2}}}"#;
    match read_answer(no_domain, &offer, &[AUTH, TUN], Some(DOMAIN)) {
        Outcome::DomainMismatch { answered, .. } => assert_eq!(answered, None),
        other => panic!("{other:?}"),
    }
}

#[test]
fn domains_are_hostnames() {
    for ok in [DOMAIN, "example.org", "a", "x-1.EXAMPLE.org"] {
        assert_eq!(validate_domain(ok), Ok(()), "{ok}");
    }
    let long_label = "a".repeat(64);
    let long_name = vec!["a".repeat(63); 4].join(".");
    for bad in [
        "",
        "a@b.org",
        "user@jlcodesource.github.io",
        ".org",
        "a..b",
        "a.",
        "-a.org",
        "a-.org",
        "a_b.org",
        "a b.org",
        "é.org",
        long_label.as_str(),
        long_name.as_str(),
    ] {
        assert!(validate_domain(bad).is_err(), "{bad:?}");
    }
}

/// Decision 0005 §2 (amended for 0006 §6): an answer may carry per-extension `Data`. The
/// server encodes it after `Accept`, and leaves it out when empty.
#[test]
fn the_answer_carries_per_extension_data() {
    let offer = Offer::of(&[AUTH]);
    let mut answer = Answer::select(&offer, &[AUTH], None);
    answer.data.insert(
        "auth".into(),
        serde_json::json!({"Name": "alice", "Key": "SHA256:x"}),
    );
    assert_eq!(
        answer.encode(),
        br#"{"ChiselRsExtensions":{"V":1,"Accept":{"auth":2},"Data":{"auth":{"Key":"SHA256:x","Name":"alice"}}}}"#
    );
}

/// The client keeps `Data` for the extensions it implements and agreed, and ignores the rest.
#[test]
fn the_client_keeps_data_only_for_agreed_extensions_it_knows() {
    let offer = Offer::of(&[AUTH, TUN]);
    let e = agreed(read_answer(
        br#"{"ChiselRsExtensions":{"V":1,"Accept":{"auth":2},"Data":{"auth":{"Name":"alice"},"tun":{"x":1},"vpn":[1]}}}"#,
        &offer,
        &[AUTH, TUN],
        None,
    ));
    assert_eq!(e.data("auth"), Some(&serde_json::json!({"Name": "alice"})));
    assert_eq!(e.data("tun"), None, "not agreed");
    assert_eq!(e.data("vpn"), None, "not implemented");
}

/// A `Data` that is not an object is a malformed answer.
#[test]
fn data_that_is_not_an_object_is_malformed() {
    let offer = Offer::of(&[AUTH]);
    assert_eq!(
        read_answer(
            br#"{"ChiselRsExtensions":{"V":1,"Accept":{"auth":2},"Data":[1]}}"#,
            &offer,
            &[AUTH],
            None,
        ),
        Outcome::Malformed
    );
}

/// Decision 0006 §6: for a key session the agreed set holds the identity the server bound.
#[test]
fn the_client_reads_the_bound_identity() {
    let offer = Offer::of(&[IDENTITY]);
    let e = agreed(read_answer(
        br#"{"ChiselRsExtensions":{"V":1,"Accept":{"identity":1},"Data":{"identity":{"Name":"alice","Key":"SHA256:abc"}}}}"#,
        &offer,
        &[IDENTITY],
        None,
    ));
    assert_eq!(
        e.identity(),
        Some(IdentityData {
            name: "alice".into(),
            key: "SHA256:abc".into(),
        })
    );
}

/// 0006 §11.2: a certificate-bound identity's data adds `Cert`, read beside [`IdentityData`],
/// which keeps its published fields; a certificate-only one has no key.
#[test]
fn a_certificate_bound_identity_names_its_certificate() {
    let offer = Offer::of(&[IDENTITY]);
    let e = agreed(read_answer(
        br#"{"ChiselRsExtensions":{"V":1,"Accept":{"identity":2},"Data":{"identity":{"Name":"alice","Cert":"SHA256:c"}}}}"#,
        &offer,
        &[IDENTITY],
        None,
    ));
    assert_eq!(e.certificate_sha256(), Some("SHA256:c"));
    assert_eq!(
        e.identity(),
        Some(IdentityData {
            name: "alice".into(),
            key: String::new(),
        })
    );
}

/// No bound identity without its data (a password session), with data that is not one, or
/// when `identity` was not agreed.
#[test]
fn without_identity_data_there_is_no_bound_identity() {
    let offer = Offer::of(&[IDENTITY]);
    for payload in [
        &br#"{"ChiselRsExtensions":{"V":1,"Accept":{"identity":1}}}"#[..],
        br#"{"ChiselRsExtensions":{"V":1,"Accept":{"identity":1},"Data":{"identity":{"Name":"alice"}}}}"#,
        br#"{"ChiselRsExtensions":{"V":1,"Accept":{},"Data":{"identity":{"Name":"alice","Key":"SHA256:abc"}}}}"#,
    ] {
        let e = agreed(read_answer(payload, &offer, &[IDENTITY], None));
        assert_eq!(e.identity(), None, "{}", String::from_utf8_lossy(payload));
    }
}
