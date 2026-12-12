//! What the admin API shows of a node's config: the part a bundle may one day push.

use chisel_core::fleet::canonical;
use chisel_core::fleet::plan::IDENTITY_FIELDS;
use serde_json::{Map, Value, json};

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
        let entries: Map<String, Value> = serde_json::from_str(content).unwrap_or_default();
        let identities: Map<String, Value> = entries
            .iter()
            .map(|(name, entry)| {
                let fields = entry.as_object().map(identity_policy).unwrap_or_default();
                (name.clone(), fields.into())
            })
            .collect();
        let config = json!({"identities": identities, "policy": policy});
        // Only a fraction has no canonical form, and no pushable field takes one.
        let bytes = canonical::encode(&config).unwrap_or_else(|_| config.to_string().into_bytes());
        let hash = canonical::digest(&bytes);
        Pushable { config, hash }
    }
}

/// An identity entry's pushable policy fields: `remotes`, `mappings` and `vpn`, the last with
/// the core's fields only (extensions keep sections of their own under it). Never a key or an
/// admin grant.
pub(crate) fn identity_policy(entry: &Map<String, Value>) -> Map<String, Value> {
    let mut fields = pick(entry, &IDENTITY_FIELDS);
    if let Some(Value::Object(vpn)) = fields.get("vpn") {
        let vpn = pick(vpn, &VPN_FIELDS);
        fields.insert("vpn".into(), vpn.into());
    }
    fields
}

/// The entries of `object` named in `fields`.
pub(crate) fn pick(object: &Map<String, Value>, fields: &[&str]) -> Map<String, Value> {
    object
        .iter()
        .filter(|(field, _)| fields.contains(&field.as_str()))
        .map(|(field, value)| (field.clone(), value.clone()))
        .collect()
}

/// The core's fields of an identity's `vpn` object.
const VPN_FIELDS: [&str; 7] = [
    "allow", "offer", "reach", "deny", "address4", "address6", "dns",
];
