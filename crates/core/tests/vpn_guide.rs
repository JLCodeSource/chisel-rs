//! `docs/vpn.md`: every identities-file example in the guide loads with the real parser, and
//! each carries a `vpn` entry. A key placeholder (`ssh-ed25519 AAAA… name`) is swapped for a
//! generated key first, as in `docs/client-keys.md`'s own examples.

use chisel_core::identities::parse_identities;
use russh::keys::PrivateKey;
use russh::keys::ssh_key::private::Ed25519Keypair;

fn guide() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/vpn.md");
    std::fs::read_to_string(path).expect("docs/vpn.md")
}

/// The bodies of the guide's ```json fences.
fn json_examples(doc: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut current: Option<String> = None;
    for line in doc.lines() {
        match (&mut current, line.trim_end()) {
            (None, "```json") => current = Some(String::new()),
            (Some(_), "```") => found.extend(current.take()),
            (Some(body), text) => {
                body.push_str(text);
                body.push('\n');
            }
            (None, _) => {}
        }
    }
    found
}

/// A real public key line for each placeholder, distinct per occurrence.
fn with_real_keys(example: &str) -> String {
    let mut out = String::new();
    let mut rest = example;
    let mut n = 0u8;
    while let Some(at) = rest.find("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAA…") {
        out.push_str(&rest[..at]);
        let after = &rest[at + "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAA…".len()..];
        let end = after.find('"').expect("a closed string");
        n += 1;
        let mut key = PrivateKey::from(Ed25519Keypair::from_seed(&[n; 32]));
        key.set_comment(after[..end].trim());
        out.push_str(&key.public_key().to_openssh().unwrap());
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

#[test]
fn every_identities_example_in_the_vpn_guide_loads() {
    let examples = json_examples(&guide());
    assert!(examples.len() >= 5, "found {} examples", examples.len());
    for example in examples {
        let ids = parse_identities(&with_real_keys(&example))
            .unwrap_or_else(|e| panic!("{example}\n{e}"));
        assert!(!ids.is_empty(), "{example}");
        assert!(ids.iter().all(|i| i.vpn.is_some()), "{example}");
    }
}
