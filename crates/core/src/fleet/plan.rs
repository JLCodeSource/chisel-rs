//! The plan of a bundle on a node (decision 0015 §5, §6): what would change, what is refused
//! and why, and what a person should know before pushing. It changes nothing. Pure: a server
//! node and a client node plan alike (decision 0017).

use serde_json::{Map, Value};

use super::limits::Ceiling;
use crate::admin::Code;

/// The node's side of a plan.
#[derive(Debug, Clone, Copy)]
pub struct Current<'a> {
    /// The node's own config as `config.get` shows it: `identities` (each identity's policy
    /// fields, by name) and `policy` (the global policy file, or null).
    pub local: &'a Value,
    /// The pushed config in force, in a bundle's shape; empty until a bundle is applied.
    pub fleet: &'a Map<String, Value>,
    /// Where the node listens: `{"host", "port"}`, if known.
    pub listen: Option<&'a Value>,
    /// The identity of the session asking, whose own access a push may cut.
    pub login: &'a str,
}

/// One changed path.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub path: String,
    pub from: Value,
    pub to: Value,
}

/// One path the node will not take.
#[derive(Debug, Clone, PartialEq)]
pub struct Refused {
    pub path: String,
    pub code: Code,
    pub reason: String,
}

/// What [`plan`] found.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct Plan {
    pub diff: Vec<Change>,
    pub refused: Vec<Refused>,
    /// Consequences to see before pushing.
    pub effects: Vec<String>,
    /// The apply must carry a confirm window: the push may cut the admin off.
    pub confirm: bool,
    /// The pushed config as it would be: [`Current::fleet`] with the accepted changes.
    pub fleet: Map<String, Value>,
}

impl Plan {
    /// `diff`, `refused` and `effects` as the `plan` answer carries them.
    pub fn to_json(&self) -> Value {
        Value::Null
    }
}

/// Plan `desired`, a bundle's config merged with this node's override, for an admin who may
/// touch `scopes`, under `ceiling`. `Err` is a bundle the node refuses whole (`Invalid`): it
/// carries something no bundle may, or has a shape the schema does not know.
pub fn plan(
    _current: &Current<'_>,
    _desired: &Map<String, Value>,
    _scopes: &[String],
    _ceiling: &Ceiling,
) -> Result<Plan, String> {
    Ok(Plan::default())
}

/// `config` with `patch` applied as a JSON merge patch (RFC 7386): the per-node override of
/// 0015 §5.
pub fn merge_patch(config: &Map<String, Value>, _patch: &Value) -> Map<String, Value> {
    config.clone()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::fleet::limits::Limits;

    fn object(value: Value) -> Map<String, Value> {
        value.as_object().expect("an object").clone()
    }

    /// The node's own files: `alice` has remotes and mappings set locally, `bob` only keys.
    fn local() -> Value {
        json!({
            "identities": {
                "alice": {"remotes": ["^a:1$"], "mappings": {"max": 4}},
                "bob": {},
            },
            "policy": {"deny": [{"to": "10.0.0.0/8"}]},
        })
    }

    fn listen() -> Value {
        json!({"host": "10.1.0.1", "port": 8080})
    }

    fn all_scopes() -> Vec<String> {
        crate::admin::SCOPES.iter().map(|s| (*s).to_owned()).collect()
    }

    fn ceiling(file: Value) -> Ceiling {
        Limits::parse(&json!({"ceiling": file}).to_string())
            .unwrap()
            .ceiling
    }

    fn run(desired: Value, scopes: &[String], ceiling: &Ceiling) -> Result<Plan, String> {
        let (local, listen, fleet) = (local(), listen(), Map::new());
        let current = Current {
            local: &local,
            fleet: &fleet,
            listen: Some(&listen),
            login: "ops",
        };
        plan(&current, &object(desired), scopes, ceiling)
    }

    fn open() -> Ceiling {
        ceiling(json!({"listen_within": ["10.0.0.0/8"], "never_internal": false}))
    }

    /// 0015 §5: planning back what `config.get` showed changes nothing.
    #[test]
    fn the_nodes_own_config_plans_to_nothing() {
        let plan = run(local(), &all_scopes(), &open()).unwrap();
        assert_eq!(plan, Plan::default());
        let with_listen = run(json!({"listen": listen()}), &all_scopes(), &open()).unwrap();
        assert!(with_listen.diff.is_empty(), "{with_listen:?}");
    }

    /// A field the node's files leave unset, in scope, is a change from null.
    #[test]
    fn an_unset_field_in_scope_is_a_change() {
        let desired = json!({"identities": {"bob": {"vpn": {"allow": ["10.9.0.0/24"]}}}});
        let plan = run(desired, &all_scopes(), &open()).unwrap();
        assert_eq!(
            plan.diff,
            [Change {
                path: "identities.bob.vpn".into(),
                from: Value::Null,
                to: json!({"allow": ["10.9.0.0/24"]}),
            }]
        );
        assert!(plan.refused.is_empty());
        assert_eq!(
            plan.fleet,
            object(json!({"identities": {"bob": {"vpn": {"allow": ["10.9.0.0/24"]}}}}))
        );
        assert_eq!(
            plan.effects,
            ["re-checks the live sessions of identity bob against its new policy"]
        );
        assert!(!plan.confirm);
        assert_eq!(
            plan.to_json(),
            json!({
                "diff": [{"path": "identities.bob.vpn", "from": null,
                          "to": {"allow": ["10.9.0.0/24"]}}],
                "refused": [],
                "effects": ["re-checks the live sessions of identity bob against its new policy"],
            })
        );
    }

    /// 0015 §6, §8 step 2: a path outside the admin's scopes is refused, not taken.
    #[test]
    fn a_path_out_of_scope_is_refused() {
        let desired = json!({"identities": {"bob": {"remotes": ["^b:1$"]}}});
        let scopes = Limits::default().scopes_for(&all_scopes());
        let plan = run(desired, &scopes, &open()).unwrap();
        assert!(plan.diff.is_empty());
        assert_eq!(
            plan.refused,
            [Refused {
                path: "identities.bob.remotes".into(),
                code: Code::NotInScope,
                reason: "identities.remotes is not in this admin's scopes on this node".into(),
            }]
        );
        assert!(plan.fleet.is_empty());
    }

    /// 0015 §6: the node's own file wins where both set a field, and a bundle may only name
    /// identities the node has.
    #[test]
    fn a_locally_set_field_and_an_unknown_identity_conflict() {
        let desired = json!({"identities": {
            "alice": {"mappings": {"max": 8}},
            "carol": {"vpn": {"allow": ["10.9.0.0/24"]}},
        }});
        let plan = run(desired, &all_scopes(), &open()).unwrap();
        assert!(plan.diff.is_empty(), "{plan:?}");
        assert_eq!(
            plan.refused,
            [
                Refused {
                    path: "identities.alice.mappings".into(),
                    code: Code::Conflict,
                    reason: "set in the node's own file, which wins".into(),
                },
                Refused {
                    path: "identities.carol".into(),
                    code: Code::Conflict,
                    reason: "no identity carol on this node: identities are created locally"
                        .into(),
                },
            ]
        );
    }

    /// 0015 §6: keys, the admin set and secrets are local only: a bundle carrying any is
    /// refused whole, never trimmed. So is a section not pushable yet, or an unknown one.
    #[test]
    fn a_bundle_with_a_local_only_field_or_an_unknown_section_is_invalid() {
        let cases = [
            (
                json!({"identities": {"bob": {"keys": ["ssh-ed25519 AAAA"]}}}),
                "identities.bob.keys is local only: no bundle carries it",
            ),
            (
                json!({"identities": {"bob": {"admin": {"role": "owner"}}}}),
                "identities.bob.admin is local only: no bundle carries it",
            ),
            (
                json!({"identities": {"bob": {"certs": []}}}),
                "identities.bob.certs is local only: no bundle carries it",
            ),
            (
                json!({"identities": {"bob": {"colour": "red"}}}),
                "identities.bob.colour is not a pushable field",
            ),
            (
                json!({"identities": {"bob": "x"}}),
                "identities.bob is not an object",
            ),
            (
                json!({"forwards": []}),
                "forwards is not pushable yet",
            ),
            (json!({"keys": {}}), "keys is not a pushable section"),
            (
                json!({"listen": {"host": "10.1.0.2", "tls_key": "k"}}),
                "listen.tls_key is not a pushable field",
            ),
        ];
        for (desired, expected) in cases {
            let err = run(desired.clone(), &all_scopes(), &open()).unwrap_err();
            assert_eq!(err, expected, "{desired}");
        }
    }

    /// A pushed field is read with the same strict grammar as the node's files.
    #[test]
    fn a_field_that_does_not_parse_is_refused() {
        let desired = json!({"identities": {"bob": {"mappings": {"max": 0}}}});
        let plan = run(desired, &all_scopes(), &open()).unwrap();
        assert_eq!(plan.refused.len(), 1, "{plan:?}");
        assert_eq!(plan.refused[0].code, Code::Invalid);
        assert!(plan.refused[0].reason.contains("out of range"), "{plan:?}");
    }

    /// 0015 §7: the ceilings bound the pushed values: `vpn_allow_within`, `mappings_max`
    /// and `never_internal`.
    #[test]
    fn values_past_a_ceiling_are_refused() {
        let ceiling = ceiling(json!({
            "vpn_allow_within": ["10.0.0.0/8"],
            "mappings_max": 5,
        }));
        let desired = json!({"identities": {"bob": {
            "vpn": {"allow": ["192.168.1.0/24"]},
            "mappings": {"max": 6},
        }}});
        let plan = run(desired, &all_scopes(), &ceiling).unwrap();
        let reasons: Vec<_> = plan
            .refused
            .iter()
            .map(|r| (r.path.as_str(), r.code, r.reason.as_str()))
            .collect();
        assert_eq!(
            reasons,
            [
                (
                    "identities.bob.mappings",
                    Code::Limit,
                    "outside the node's ceiling: max 6 is over mappings_max 5"
                ),
                (
                    "identities.bob.vpn",
                    Code::Limit,
                    "outside the node's ceiling: allow 192.168.1.0/24 is not within vpn_allow_within"
                ),
            ]
        );
        let within = json!({"identities": {"bob": {
            "vpn": {"allow": ["10.9.0.0/24"]},
            "mappings": {"max": 5},
        }}});
        assert!(run(within, &all_scopes(), &ceiling).unwrap().refused.is_empty());

        let internal = json!({"identities": {"bob": {"mappings": {
            "max": 1, "forward": [{"to": "127.0.0.0/8", "ports": "22"}],
        }}}});
        let strict = run(internal.clone(), &all_scopes(), &ceiling).unwrap();
        assert_eq!(
            strict.refused[0].reason,
            "outside the node's ceiling: forward to 127.0.0.0/8 reaches internal addresses \
             (never_internal)"
        );
        let lifted = run(internal, &all_scopes(), &open()).unwrap();
        assert!(lifted.refused.is_empty(), "{lifted:?}");
    }

    /// 0015 §6: a listen address must lie within `listen_within` and `listen_ports`, and
    /// moving it needs a confirm window, confirmed over the new address.
    #[test]
    fn a_listen_address_is_bounded_and_needs_a_confirm_window() {
        let ceiling = ceiling(json!({
            "listen_within": ["10.0.0.0/8"], "listen_ports": "8000-9000"}));
        let moved = run(
            json!({"listen": {"host": "10.1.0.2", "port": 8443}}),
            &all_scopes(),
            &ceiling,
        )
        .unwrap();
        assert_eq!(
            moved.diff,
            [Change {
                path: "listen".into(),
                from: listen(),
                to: json!({"host": "10.1.0.2", "port": 8443}),
            }]
        );
        assert!(moved.confirm);
        assert_eq!(
            moved.effects,
            ["moves the node's listener from 10.1.0.1:8080 to 10.1.0.2:8443: the apply needs a \
              confirm window of at least 60 s, confirmed over the new address"]
        );
        for (to, why) in [
            (json!({"host": "192.168.0.1", "port": 8443}), "192.168.0.1 is not within listen_within"),
            (json!({"host": "10.1.0.2", "port": 80}), "port 80 is not within listen_ports 8000-9000"),
        ] {
            let plan = run(json!({"listen": to}), &all_scopes(), &ceiling).unwrap();
            assert_eq!(plan.refused[0].code, Code::Limit);
            assert_eq!(
                plan.refused[0].reason,
                format!("outside the node's ceiling: {why}")
            );
        }
        let none = run(
            json!({"listen": {"host": "10.1.0.2", "port": 8443}}),
            &all_scopes(),
            &Limits::default().ceiling,
        )
        .unwrap();
        assert_eq!(
            none.refused[0].reason,
            "outside the node's ceiling: the node names no listen_within"
        );
        let bad = run(json!({"listen": {"host": "gw", "port": 1}}), &all_scopes(), &open());
        assert_eq!(bad.unwrap().refused[0].code, Code::Invalid);
    }

    /// 0015 §6, §8: a push that changes the session's own identity may cut it off, so it
    /// needs a confirm window.
    #[test]
    fn changing_the_admins_own_identity_needs_a_confirm_window() {
        let (local, fleet) = (json!({"identities": {"ops": {}}, "policy": null}), Map::new());
        let current = Current {
            local: &local,
            fleet: &fleet,
            listen: None,
            login: "ops",
        };
        let desired = object(json!({"identities": {"ops": {"vpn": {"allow": ["10.9.0.0/24"]}}}}));
        let plan = plan(&current, &desired, &all_scopes(), &open()).unwrap();
        assert!(plan.confirm);
        assert_eq!(
            plan.effects,
            ["changes the policy of ops, this session's own identity: the apply needs a \
              confirm window of at least 60 s"]
        );
    }

    /// The global policy file: its fields are pushable where the local file leaves them unset.
    #[test]
    fn the_global_policy_merges_by_field() {
        let desired = json!({"policy": {"deny": [{"to": "10.0.0.0/8"}], "allow": [{"to": "10.9.0.0/24"}]}});
        let plan = run(desired, &all_scopes(), &open()).unwrap();
        assert_eq!(
            plan.diff,
            [Change {
                path: "policy.allow".into(),
                from: Value::Null,
                to: json!([{"to": "10.9.0.0/24"}]),
            }]
        );
        let changed = json!({"policy": {"deny": []}});
        let plan = run(changed, &all_scopes(), &open()).unwrap();
        assert_eq!(plan.refused[0].path, "policy.deny");
        assert_eq!(plan.refused[0].code, Code::Conflict);
    }

    /// Once a bundle is applied, a field it set and the next one leaves out is removed.
    #[test]
    fn a_pushed_field_left_out_is_removed() {
        let (local, listen) = (local(), listen());
        let fleet = object(json!({"identities": {"bob": {"vpn": {"allow": ["10.9.0.0/24"]}}}}));
        let current = Current {
            local: &local,
            fleet: &fleet,
            listen: Some(&listen),
            login: "ops",
        };
        let plan = plan(&current, &object(json!({})), &all_scopes(), &open()).unwrap();
        assert_eq!(
            plan.diff,
            [Change {
                path: "identities.bob.vpn".into(),
                from: json!({"allow": ["10.9.0.0/24"]}),
                to: Value::Null,
            }]
        );
        assert!(plan.fleet.is_empty(), "{plan:?}");
    }

    /// 0015 §5: a node's override patches the shared config, and null removes a field.
    #[test]
    fn an_override_is_a_merge_patch() {
        let config = object(json!({
            "identities": {"bob": {"vpn": {"allow": ["10.9.0.0/24"]}, "mappings": {"max": 2}}},
            "policy": {"deny": []},
        }));
        let patch = json!({"identities": {"bob": {"mappings": null, "remotes": ["^b$"]}}, "policy": null});
        assert_eq!(
            merge_patch(&config, &patch),
            object(json!({
                "identities": {"bob": {"vpn": {"allow": ["10.9.0.0/24"]}, "remotes": ["^b$"]}},
            }))
        );
        assert_eq!(merge_patch(&config, &Value::Null), config);
    }
}
