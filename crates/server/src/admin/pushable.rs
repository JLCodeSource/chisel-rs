//! What the admin API shows of a node's config: the part a bundle may one day push.

use chisel_core::fleet::canonical;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

/// The pushable config (decision 0015 §6) as the node's files say it now.
#[derive(Debug, Default)]
pub(crate) struct Pushable {
    /// The identities' policy fields and the global policy: never a key, never an admin grant.
    pub config: Value,
    /// `sha256:<hex>` of `config` as canonical JSON, the bytes bundles are signed over.
    pub hash: String,
}

impl Pushable {
    /// Take the policy fields out of the identities file's `content`, which parsed, by name:
    /// whatever is not listed here stays on the node.
    pub(crate) fn of(content: &str, policy: Option<Value>) -> Pushable {
        let keep = |object: &Value, fields: &[&str]| -> Map<String, Value> {
            fields
                .iter()
                .filter_map(|f| Some(((*f).to_owned(), object.get(f)?.clone())))
                .collect()
        };
        let entries: Map<String, Value> = serde_json::from_str(content).unwrap_or_default();
        let identities: Map<String, Value> = entries
            .iter()
            .map(|(name, entry)| {
                let mut kept = keep(entry, &["remotes", "mappings", "vpn"]);
                // Extensions keep sections of their own under `vpn`.
                if let Some(vpn) = kept.get_mut("vpn") {
                    *vpn = keep(vpn, &VPN_FIELDS).into();
                }
                (name.clone(), kept.into())
            })
            .collect();
        let config = json!({"identities": identities, "policy": policy});
        // Only a fraction has no canonical form, and no pushable field takes one.
        let bytes = canonical::encode(&config).unwrap_or_else(|_| config.to_string().into_bytes());
        let hash = Sha256::digest(bytes)
            .iter()
            .fold("sha256:".to_owned(), |hex, byte| format!("{hex}{byte:02x}"));
        Pushable { config, hash }
    }
}

/// The core's fields of an identity's `vpn` object.
const VPN_FIELDS: [&str; 7] = [
    "allow", "offer", "reach", "deny", "address4", "address6", "dns",
];
