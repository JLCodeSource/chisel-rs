//! A node's admin limits (decision 0015 §7): the local, un-pushable file that bounds every
//! admin, whatever its grant says. Pure: a server node and a client node read it alike
//! (decision 0017).

use serde_json::Value;

use crate::prefix::Prefix;

/// What `--admin-limits` says, or the defaults of a node without the file.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// The most the node lets any admin change: a grant's scopes are intersected with these.
    pub scopes: Vec<String>,
    pub ceiling: Ceiling,
    /// A floor for the distinct signers a bundle needs, raising whatever the grant asks.
    pub approvals: u32,
    pub apply: Apply,
    /// The longest `not_after` the node accepts on a grant, in days; `None`: the flag's.
    pub max_grant_days: Option<u32>,
}

/// Bounds on what a pushed config may grant, checked on the result.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Ceiling {
    /// Every pushed `vpn.allow` network must lie within one of these; `None`: unbounded.
    pub vpn_allow_within: Option<Vec<Prefix>>,
    /// The addresses a pushed `listen` may bind; empty: none.
    pub listen_within: Vec<Prefix>,
    /// The ports a pushed `listen` may bind, inclusive.
    pub listen_ports: (u16, u16),
    /// A cap on a pushed `mappings.max`.
    pub mappings_max: Option<u16>,
    /// A pushed mapping may not lift the internal-address refusal of 0011.
    pub never_internal: bool,
}

/// What the node does with a verified bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Apply {
    /// Apply it.
    Auto,
    /// Hold it until the local operator accepts it.
    LocalApproval,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            scopes: Vec::new(),
            ceiling: Ceiling {
                vpn_allow_within: None,
                listen_within: Vec::new(),
                listen_ports: (0, 0),
                mappings_max: None,
                never_internal: false,
            },
            approvals: 0,
            apply: Apply::Auto,
            max_grant_days: None,
        }
    }
}

impl Limits {
    /// Read a limits file's content.
    pub fn parse(_text: &str) -> Result<Limits, String> {
        Ok(Limits::default())
    }

    /// The scopes an admin whose grant names `grant` may touch on this node.
    pub fn scopes_for(&self, _grant: &[String]) -> Vec<String> {
        Vec::new()
    }

    /// The distinct signers a bundle needs for a grant asking for `grant`.
    pub fn approvals_for(&self, grant: u32) -> u32 {
        grant
    }

    /// What `describe` reports of the limits.
    pub fn describe(&self) -> Value {
        Value::Null
    }
}

/// Whether `scopes` covers `scope`: it names it, or a scope it is part of.
pub fn covers(_scopes: &[String], _scope: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    fn prefixes(list: &[&str]) -> Vec<Prefix> {
        list.iter().map(|p| Prefix::parse(p).unwrap()).collect()
    }

    /// 0015 §7: without the file, the default scopes leave out `identities.remotes`,
    /// `listen` and `forwards`, one signer is enough and verified bundles apply.
    #[test]
    fn the_defaults_are_narrow() {
        let limits = Limits::default();
        assert_eq!(
            limits.scopes,
            strings(&["identities.vpn", "identities.mappings", "policy"])
        );
        assert_eq!(limits.approvals, 1);
        assert_eq!(limits.apply, Apply::Auto);
        assert_eq!(limits.max_grant_days, None);
        assert_eq!(limits.ceiling.vpn_allow_within, None);
        assert!(limits.ceiling.listen_within.is_empty());
        assert_eq!(limits.ceiling.listen_ports, (1024, 65535));
        assert!(limits.ceiling.never_internal);
        assert_eq!(Limits::parse("{}").unwrap(), limits);
    }

    /// 0015 §7's example file reads as written.
    #[test]
    fn the_example_file_reads() {
        let limits = Limits::parse(
            &json!({
                "scopes": ["identities.vpn", "identities.mappings", "policy", "listen"],
                "ceiling": {
                    "vpn_allow_within": ["10.0.0.0/8", "192.168.0.0/16"],
                    "listen_within": ["10.0.0.0/8", "127.0.0.0/8"],
                    "listen_ports": "1024-65535",
                    "mappings_max": 20,
                    "never_internal": false
                },
                "approvals": 2,
                "apply": "local-approval",
                "max_grant_days": 7
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(limits.scopes.len(), 4);
        assert_eq!(
            limits.ceiling.vpn_allow_within,
            Some(prefixes(&["10.0.0.0/8", "192.168.0.0/16"]))
        );
        assert_eq!(
            limits.ceiling.listen_within,
            prefixes(&["10.0.0.0/8", "127.0.0.0/8"])
        );
        assert_eq!(limits.ceiling.listen_ports, (1024, 65535));
        assert_eq!(limits.ceiling.mappings_max, Some(20));
        assert!(!limits.ceiling.never_internal);
        assert_eq!(limits.approvals, 2);
        assert_eq!(limits.apply, Apply::LocalApproval);
        assert_eq!(limits.max_grant_days, Some(7));
    }

    /// The file is strict, as the identities file is: a mistake fails the load, never a
    /// silent default. Keys designed for later slices (`pull`, `join_*`) are refused too
    /// until a node acts on them.
    #[test]
    fn a_bad_file_fails_the_load() {
        let cases = [
            (json!({"scope": []}), "unknown field `scope`"),
            (json!({"pull": {}}), "unknown field `pull`"),
            (json!({"join_role": "reader"}), "unknown field `join_role`"),
            (json!({"scopes": ["keys"]}), "unknown scope \"keys\""),
            (json!({"approvals": 0}), "approvals must be at least 1"),
            (json!({"apply": "always"}), "apply is \"always\""),
            (json!({"max_grant_days": 0}), "max_grant_days must be at least 1"),
            (json!({"ceiling": {"cap": 1}}), "unknown field `cap`"),
            (
                json!({"ceiling": {"vpn_allow_within": ["10.0.0.0/33"]}}),
                "vpn_allow_within",
            ),
            (
                json!({"ceiling": {"listen_ports": "9000-80"}}),
                "listen_ports \"9000-80\"",
            ),
            (
                json!({"ceiling": {"listen_ports": "http"}}),
                "listen_ports \"http\"",
            ),
            (json!({"ceiling": {"mappings_max": 0}}), "mappings_max"),
        ];
        for (file, expected) in cases {
            let err = Limits::parse(&file.to_string()).unwrap_err();
            assert!(err.contains(expected), "{file}: {err}");
        }
        assert!(Limits::parse("[]").is_err());
        assert!(Limits::parse("{").is_err());
    }

    /// 0015 §7: a grant's scopes are intersected with the node's, where a scope covers the
    /// scopes under it (`identities` covers `identities.vpn`).
    #[test]
    fn scopes_are_the_intersection_with_parents_covering_children() {
        let limits = Limits::default();
        assert_eq!(
            limits.scopes_for(&strings(&["identities"])),
            strings(&["identities.mappings", "identities.vpn"])
        );
        assert_eq!(
            limits.scopes_for(&strings(&["policy", "listen"])),
            strings(&["policy"])
        );
        assert!(limits.scopes_for(&[]).is_empty());
        let wide = Limits::parse(r#"{"scopes": ["identities", "listen"]}"#).unwrap();
        assert_eq!(
            wide.scopes_for(&strings(&["identities", "listen", "policy"])),
            strings(&[
                "identities",
                "identities.mappings",
                "identities.remotes",
                "identities.vpn",
                "listen"
            ])
        );
        assert!(covers(&strings(&["identities"]), "identities.remotes"));
        assert!(!covers(&strings(&["identities.vpn"]), "identities"));
        assert!(!covers(&strings(&["identities.vpn"]), "identities.remotes"));
    }

    /// 0015 §7: the node's `approvals` is a floor, never a ceiling.
    #[test]
    fn approvals_are_the_higher_of_grant_and_floor() {
        let floor = Limits::parse(r#"{"approvals": 2}"#).unwrap();
        assert_eq!(floor.approvals_for(1), 2);
        assert_eq!(floor.approvals_for(3), 3);
        assert_eq!(Limits::default().approvals_for(1), 1);
    }

    /// `describe` reports the scopes and the floor (0015 §3).
    #[test]
    fn describe_reports_scopes_and_approvals() {
        assert_eq!(
            Limits::default().describe(),
            json!({"scopes": ["identities.vpn", "identities.mappings", "policy"], "approvals": 1})
        );
    }
}
