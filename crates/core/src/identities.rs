//! The `--identities` file (decision 0006 §2): client ed25519 keys, each bound to one named
//! identity with its own remote ACL. chisel-rs only, read only with `--extended`.

use std::collections::BTreeMap;

use russh::keys::{Algorithm, HashAlg, PublicKey};
use serde::{Deserialize, Serialize};

use crate::extensions::Capability;
use crate::mappings::{MappingPolicy, parse_policy};
use crate::users::{AddrPattern, AuthfileError};

/// The `identity` extension (decision 0006 §6): version 1. It uses SSH's own `publickey`
/// method and the `config` exchange, so it needs no wire names.
pub const CAPABILITY: Capability = Capability {
    name: "identity",
    versions: &[1],
    wire_names: false,
};

/// What the server bound a key session to, sent as the answer's `Data.identity` (§6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityData {
    #[serde(rename = "Name")]
    pub name: String,
    /// The key's fingerprint, `SHA256:…`.
    #[serde(rename = "Key")]
    pub key: String,
}

impl IdentityData {
    /// The value for the answer's `Data` map, under [`CAPABILITY`]'s name.
    pub fn to_value(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("two strings serialise")
    }
}

/// One identity: a name, the keys that authenticate as it and the addresses it may reach.
#[derive(Debug, Clone)]
pub struct Identity {
    pub name: String,
    pub keys: Vec<IdentityKey>,
    /// Address regexes, with the authfile's semantics (`""`/`"*"` allow all); empty allows
    /// nothing.
    pub remotes: Vec<AddrPattern>,
    /// Dynamic mappings (decision 0011 §3); `None` grants none.
    pub mappings: Option<MappingPolicy>,
}

impl Identity {
    /// Like an authfile user's `HasAccess`: any pattern matches anywhere in `addr`.
    pub fn has_access(&self, addr: &str) -> bool {
        self.remotes.iter().any(|p| p.is_match(addr))
    }
}

/// A public key of an identity.
#[derive(Debug, Clone)]
pub struct IdentityKey {
    pub key: PublicKey,
    /// OpenSSH's `SHA256:<base64>`, as `ssh-keygen -lf` prints it.
    pub fingerprint: String,
    /// The key line's comment, for logs only.
    pub comment: String,
}

/// OpenSSH's `SHA256:<base64, no padding>` fingerprint of `key`.
pub fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

/// Why the identities file was refused; `Display` is the log and startup line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentitiesError(String);

impl std::fmt::Display for IdentitiesError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Invalid identities file: {}", self.0)
    }
}

impl std::error::Error for IdentitiesError {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawIdentity {
    keys: Vec<String>,
    #[serde(default)]
    remotes: Vec<String>,
    mappings: Option<serde_json::Value>,
}

/// Parse the content of an `--identities` file. Identities are returned sorted by name.
pub fn parse_identities(content: &str) -> Result<Vec<Identity>, IdentitiesError> {
    let err = |m: String| IdentitiesError(m);
    let raw: BTreeMap<String, RawIdentity> =
        serde_json::from_str(content).map_err(|e| err(e.to_string()))?;
    let mut owners: BTreeMap<String, String> = BTreeMap::new();
    let mut identities = Vec::with_capacity(raw.len());
    for (name, raw) in raw {
        if name.is_empty() {
            return Err(err("empty identity name".into()));
        }
        if name.contains(':') {
            return Err(err(format!("identity name {name:?} contains ':'")));
        }
        if raw.keys.is_empty() {
            return Err(err(format!("identity {name:?} has no keys")));
        }
        let keys = raw
            .keys
            .iter()
            .map(|line| parse_key(line).map_err(|e| err(format!("identity {name:?}: {e}"))))
            .collect::<Result<Vec<_>, _>>()?;
        for key in &keys {
            if let Some(owner) = owners.insert(key.fingerprint.clone(), name.clone()) {
                return Err(err(format!(
                    "key {} appears under both {owner:?} and {name:?}",
                    key.fingerprint
                )));
            }
        }
        let remotes = raw
            .remotes
            .into_iter()
            .map(AddrPattern::from_remote)
            .collect::<Result<_, AuthfileError>>()
            .map_err(|e| err(format!("identity {name:?}: {e}")))?;
        let mappings = raw
            .mappings
            .as_ref()
            .map(parse_policy)
            .transpose()
            .map_err(|e| err(format!("identity {name:?}: mappings: {e}")))?;
        identities.push(Identity {
            name,
            keys,
            remotes,
            mappings,
        });
    }
    Ok(identities)
}

/// An OpenSSH public key line, ed25519 only (decision 0006 §1).
fn parse_key(line: &str) -> Result<IdentityKey, String> {
    let key = PublicKey::from_openssh(line).map_err(|e| format!("invalid public key: {e}"))?;
    if key.algorithm() != Algorithm::Ed25519 {
        return Err(format!(
            "key type {} is not supported (ssh-ed25519 only)",
            key.algorithm()
        ));
    }
    Ok(IdentityKey {
        fingerprint: fingerprint(&key),
        comment: key.comment().to_string(),
        key,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Throwaway test keys, generated with `ssh-keygen -t ed25519` for these tests only.
    const ALICE: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIIaLqrg61J/Pc+UZJBwyUWikv/ME1kk5lZV2ybPFhIuS test-alice";
    const PHONE: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIPN6WNj6u5fz7m/LoOfHIlhVBzboYRegIPMlSOavaUbo test-phone";
    const CI: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIM4WgJQhdSozBGmCUQUYVUjSvJUSa1TzKKDLEU4+rGmA test-ci";
    const ECDSA: &str = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBLQAZGCddyC2T4/Zv0s1AG4uUMEW8Csw+c85OULC4G/GPedkY6mpRIMo85jRHQSARtzBwpBVwT9wvWSK/FdWjVo= test-ecdsa";

    fn parse(json: serde_json::Value) -> Result<Vec<Identity>, IdentitiesError> {
        parse_identities(&json.to_string())
    }

    fn error(json: serde_json::Value) -> String {
        parse(json).unwrap_err().to_string()
    }

    #[test]
    fn identities_carry_their_keys_fingerprints_and_remotes() {
        let ids = parse(serde_json::json!({
            "alice": {"keys": [ALICE, PHONE], "remotes": ["^0.0.0.0:3000$"]},
            "ci": {"keys": [CI], "remotes": ["*"]},
        }))
        .unwrap();
        assert_eq!(ids.len(), 2);
        let alice = &ids[0];
        assert_eq!(alice.name, "alice");
        // `ssh-keygen -lf` prints these for the two keys.
        let fingerprints: Vec<_> = alice.keys.iter().map(|k| k.fingerprint.as_str()).collect();
        assert_eq!(
            fingerprints,
            [
                "SHA256:dI+nx3aKOLMZ2YNAT7RpHcAJbdd+pQ+6+bTH3wZCkqg",
                "SHA256:POgvLkkEfy0XJ6yWqoZg2O5ZllTvyRUpVA1K/o+Hhc0",
            ]
        );
        assert_eq!(alice.keys[0].comment, "test-alice");
        assert!(alice.has_access("0.0.0.0:3000"));
        assert!(!alice.has_access("0.0.0.0:3001"));
        let ci = &ids[1];
        assert_eq!(
            ci.keys[0].fingerprint,
            "SHA256:phPuN9hvYeCP82Kw53XVw00wIRdi4hpnYOgRYJH+AXk"
        );
        assert!(ci.has_access("anything:1"), "\"*\" allows everything");
    }

    #[test]
    fn absent_or_empty_remotes_allow_nothing() {
        let ids = parse(serde_json::json!({
            "a": {"keys": [ALICE]},
            "b": {"keys": [PHONE], "remotes": []},
        }))
        .unwrap();
        assert!(ids.iter().all(|i| !i.has_access("0.0.0.0:3000")));
    }

    #[test]
    fn empty_string_remote_allows_everything() {
        let ids = parse(serde_json::json!({"a": {"keys": [ALICE], "remotes": [""]}})).unwrap();
        assert!(ids[0].has_access("R:0.0.0.0:80"));
    }

    #[test]
    fn a_key_under_two_identities_fails_the_load() {
        assert_eq!(
            error(serde_json::json!({
                "alice": {"keys": [ALICE]},
                "bob": {"keys": [PHONE, ALICE]},
            })),
            "Invalid identities file: key SHA256:dI+nx3aKOLMZ2YNAT7RpHcAJbdd+pQ+6+bTH3wZCkqg \
             appears under both \"alice\" and \"bob\""
        );
        assert_eq!(
            error(serde_json::json!({"alice": {"keys": [ALICE, ALICE]}})),
            "Invalid identities file: key SHA256:dI+nx3aKOLMZ2YNAT7RpHcAJbdd+pQ+6+bTH3wZCkqg \
             appears under both \"alice\" and \"alice\""
        );
    }

    #[test]
    fn names_must_be_non_empty_and_free_of_colons() {
        assert_eq!(
            error(serde_json::json!({"alice:pw": {"keys": [ALICE]}})),
            "Invalid identities file: identity name \"alice:pw\" contains ':'"
        );
        assert_eq!(
            error(serde_json::json!({"": {"keys": [ALICE]}})),
            "Invalid identities file: empty identity name"
        );
    }

    #[test]
    fn unknown_fields_fail_the_load() {
        let err = error(serde_json::json!({"alice": {"keys": [ALICE], "remote": ["*"]}}));
        assert!(
            err.starts_with("Invalid identities file: ") && err.contains("unknown field `remote`"),
            "{err}"
        );
    }

    #[test]
    fn keys_are_required_and_non_empty() {
        let err = error(serde_json::json!({"alice": {"remotes": ["*"]}}));
        assert!(err.contains("missing field `keys`"), "{err}");
        assert_eq!(
            error(serde_json::json!({"alice": {"keys": []}})),
            "Invalid identities file: identity \"alice\" has no keys"
        );
    }

    #[test]
    fn only_ed25519_keys_are_supported() {
        assert_eq!(
            error(serde_json::json!({"alice": {"keys": [ECDSA]}})),
            "Invalid identities file: identity \"alice\": key type ecdsa-sha2-nistp256 \
             is not supported (ssh-ed25519 only)"
        );
    }

    #[test]
    fn a_malformed_key_fails_the_load() {
        let err = error(serde_json::json!({"alice": {"keys": ["ssh-ed25519 !!!"]}}));
        assert!(
            err.starts_with("Invalid identities file: identity \"alice\": invalid public key"),
            "{err}"
        );
    }

    #[test]
    fn a_bad_remote_regex_fails_the_load() {
        assert_eq!(
            error(serde_json::json!({"alice": {"keys": [ALICE], "remotes": ["("]}})),
            "Invalid identities file: identity \"alice\": Invalid address regex"
        );
    }

    /// Decision 0006 §6: the `identity` capability, version 1, with no wire names of its own.
    #[test]
    fn the_identity_capability_is_version_1_without_wire_names() {
        assert_eq!(CAPABILITY.name, "identity");
        assert_eq!(CAPABILITY.versions, &[1]);
        const { assert!(!CAPABILITY.wire_names) };
    }

    /// §6: the answer's `Data.identity` object is `{"Name":…,"Key":…}`, and reads back.
    #[test]
    fn identity_data_is_name_and_key() {
        let data = IdentityData {
            name: "alice".into(),
            key: "SHA256:abc".into(),
        };
        let value = serde_json::to_value(&data).unwrap();
        assert_eq!(
            value,
            serde_json::json!({"Name": "alice", "Key": "SHA256:abc"})
        );
        assert_eq!(serde_json::from_value::<IdentityData>(value).unwrap(), data);
    }

    /// The public line of an ed25519 key made up at run time: no key material in the source.
    fn generated_key(comment: &str) -> String {
        use russh::keys::PrivateKey;
        use russh::keys::ssh_key::private::Ed25519Keypair;
        use std::hash::BuildHasher;
        let state = std::collections::hash_map::RandomState::new();
        let mut seed = [0u8; 32];
        for (i, chunk) in seed.chunks_mut(8).enumerate() {
            chunk.copy_from_slice(&state.hash_one(i).to_le_bytes());
        }
        let mut key = PrivateKey::from(Ed25519Keypair::from_seed(&seed));
        key.set_comment(comment);
        key.public_key().to_openssh().unwrap()
    }

    /// Decision 0011 §3: `mappings` is the identity's dynamic-mapping permission; absent
    /// grants nothing.
    #[test]
    fn mappings_are_an_identitys_permission() {
        let ids = parse(serde_json::json!({
            "alice": {"keys": [generated_key("test-alice")], "mappings": {
                "max": 2,
                "reverse": [{"bind": "127.0.0.1", "ports": "20000-20999"}]
            }},
            "ci": {"keys": [generated_key("test-ci")]},
        }))
        .unwrap();
        let alice = ids[0].mappings.as_ref().expect("alice has mappings");
        assert_eq!(alice.max, 2);
        assert!(
            alice
                .check_reverse("127.0.0.1", 20080, crate::mappings::Proto::Tcp, false)
                .is_ok()
        );
        assert!(ids[1].mappings.is_none(), "absent grants nothing");
    }

    #[test]
    fn a_bad_mappings_permission_fails_the_load_naming_the_identity() {
        let key = generated_key("test-alice");
        assert_eq!(
            error(serde_json::json!({"alice": {"keys": [key], "mappings": {"max": 0}}})),
            "Invalid identities file: identity \"alice\": mappings: max 0 is out of range (1 to 256)"
        );
        let err =
            error(serde_json::json!({"alice": {"keys": [key], "mappings": {"max": 1, "x": 1}}}));
        assert!(
            err.starts_with("Invalid identities file: identity \"alice\": mappings: ")
                && err.contains("unknown field `x`"),
            "{err}"
        );
    }

    #[test]
    fn malformed_json_fails_the_load() {
        let err = parse_identities("[").unwrap_err().to_string();
        assert!(err.starts_with("Invalid identities file: "), "{err}");
    }
}
