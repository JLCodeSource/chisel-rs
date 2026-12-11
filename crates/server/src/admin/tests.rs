//! Decision 0015 step 1, in process: an extended server with `--admin`, driven by a raw SSH
//! client that speaks the `admin@D` frames itself.

use std::sync::Arc;
use std::time::Duration;

use chisel_core::extensions::Negotiation;
use russh::client;
use russh::keys::PrivateKeyWithHashAlg;
use russh::server::GlobalRequestReply;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::identities::test_keys::*;
use crate::identities::tests::File;
use crate::session::Options;
use crate::session::tests::{Client, connect_ssh};

const DOMAIN: &str = "jlcodesource.github.io";
const CHANNEL: &str = "admin@jlcodesource.github.io";

/// `alice` is a reader, `ci` has no grant, `phone`'s grant has expired.
fn people() -> Value {
    json!({
        "alice": {"keys": [alice().line], "remotes": ["^0.0.0.0:1$"],
                  "admin": {"role": "reader", "scopes": ["policy"]}},
        "ci": {"keys": [ci().line], "remotes": ["*"]},
        "phone": {"keys": [phone().line], "admin": {
            "role": "operator", "not_after": "2020-01-01T00:00:00Z"}},
    })
}

/// A throwaway node: its identities file, its audit file and its hub.
struct Node {
    file: File,
    ids: Arc<Identities>,
    hub: Arc<Hub>,
    audit: String,
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.audit);
    }
}

fn node_id() -> String {
    let key = chisel_core::keys::PrivateKey::from_seed(b"config-first").host_key();
    chisel_core::identities::fingerprint(key.ssh_key().public_key())
}

fn node(tag: &str, identities: &Value) -> Node {
    let file = File::new(&format!("admin-{tag}"), identities);
    let ids = Arc::new(
        Identities::load_admin(file.path(), Arc::default(), crate::log::stderr(), 30).unwrap(),
    );
    let audit = format!("{}.admin-audit.jsonl", file.path());
    let _ = std::fs::remove_file(&audit);
    let hub = Hub::new(
        Settings {
            node: node_id(),
            name: "gw-a".into(),
            audit: audit.clone(),
        },
        ids.clone(),
    )
    .unwrap();
    Node {
        file,
        ids,
        hub: Arc::new(hub),
        audit,
    }
}

fn options(node: &Node, admin: bool) -> Options {
    let mut capabilities = vec![chisel_core::identities::CAPABILITY];
    if admin {
        capabilities.push(chisel_core::admin::CAPABILITY);
    }
    Options {
        identities: Some(node.ids.clone()),
        extensions: Some(Negotiation {
            capabilities,
            domain: Some(DOMAIN.into()),
        }),
        admin: admin.then(|| node.hub.clone()),
        ..Options::default()
    }
}

type Handle = client::Handle<Client>;
type Stop = tokio::sync::oneshot::Sender<()>;

/// Authenticate `key` and send a `config` offering `identity` and `admin`.
async fn login(options: Options, key: &TestKey) -> (Handle, Value, Stop) {
    let (mut handle, stop) = connect_ssh(options).await;
    let auth = handle
        .authenticate_publickey("", PrivateKeyWithHashAlg::new(key.private.clone(), None))
        .await
        .unwrap();
    assert!(auth.success());
    let offer = br#"{"Version":"v","Remotes":null,"ChiselRsExtensions":{"V":1,"Offer":{"identity":[1],"admin":[1]}}}"#;
    let reply = match handle.global_request("config", offer).await.unwrap() {
        GlobalRequestReply::Success(payload) => {
            let mut v: Value = serde_json::from_slice(&payload).unwrap();
            v["ChiselRsExtensions"].take()
        }
        other => panic!("config refused: {other:?}"),
    };
    (handle, reply, stop)
}

/// One `admin@D` channel.
struct Admin(russh::ChannelStream<client::Msg>);

impl Admin {
    async fn open(handle: &Handle) -> Result<Admin, russh::Error> {
        let channel = handle.channel_open_custom(CHANNEL, &[]).await?;
        Ok(Admin(channel.into_stream()))
    }

    async fn send(&mut self, request: &Value) {
        let body = serde_json::to_vec(request).unwrap();
        self.0.write_u32(body.len() as u32).await.unwrap();
        self.0.write_all(&body).await.unwrap();
        self.0.flush().await.unwrap();
    }

    /// The next frame; `None` once the node closes the channel.
    async fn next(&mut self) -> Option<Value> {
        let read = async {
            let len = self.0.read_u32().await.ok()?;
            let mut body = vec![0; len as usize];
            self.0.read_exact(&mut body).await.ok()?;
            Some(serde_json::from_slice(&body).unwrap())
        };
        tokio::time::timeout(Duration::from_secs(5), read)
            .await
            .expect("a frame or EOF in time")
    }

    async fn call(&mut self, request: Value) -> Value {
        self.send(&request).await;
        self.next().await.expect("a reply")
    }
}

#[tokio::test]
async fn a_reader_agrees_admin_and_is_told_its_grant() {
    let node = node("agree", &people());
    let (_handle, answer, _stop) = login(options(&node, true), alice()).await;
    assert_eq!(answer["Accept"], json!({"identity": 1, "admin": 1}));
    assert_eq!(
        answer["Data"]["admin"],
        json!({"role": "reader", "scopes": ["policy"]})
    );
}

/// 0015 §4: no grant, or an expired one, agrees nothing, and the channel type is unknown.
#[tokio::test]
async fn without_a_live_grant_admin_is_not_agreed_and_the_channel_is_unknown() {
    let node = node("nogrant", &people());
    for key in [ci(), phone()] {
        let (handle, answer, _stop) = login(options(&node, true), key).await;
        assert_eq!(answer["Accept"], json!({"identity": 1}), "{answer}");
        assert!(Admin::open(&handle).await.is_err());
    }
}

/// Without `--admin` nothing is offered, whatever the identities say.
#[tokio::test]
async fn a_node_without_admin_never_agrees_it() {
    let node = node("never", &people());
    let (handle, answer, _stop) = login(options(&node, false), alice()).await;
    assert_eq!(answer["Accept"], json!({"identity": 1}));
    assert!(Admin::open(&handle).await.is_err());
}

#[tokio::test]
async fn describe_reports_the_node() {
    let node = node("describe", &people());
    let (handle, _, _stop) = login(options(&node, true), alice()).await;
    let mut admin = Admin::open(&handle).await.unwrap();
    let reply = admin.call(json!({"id": 7, "op": "describe"})).await;
    assert_eq!(reply["id"], 7);
    let info = &reply["ok"];
    assert_eq!(info["node"], node_id(), "{reply}");
    assert_eq!(info["name"], "gw-a");
    assert_eq!(info["version"], chisel_core::BUILD_VERSION);
    assert_eq!(info["extensions"], json!(["identity", "admin"]));
    assert_eq!(info["links"], json!([]));
    assert_eq!(info["config"]["seq"], 0);
    assert!(
        info["config"]["hash"]
            .as_str()
            .unwrap()
            .starts_with("sha256:"),
        "{reply}"
    );
    assert_eq!(info["limits"]["approvals"], 1);
}

/// 0015 §6: the config body holds policy fields, never keys or admin grants.
#[tokio::test]
async fn config_get_holds_no_keys_and_no_admin_set() {
    let node = node("config", &people());
    let (handle, _, _stop) = login(options(&node, true), alice()).await;
    let mut admin = Admin::open(&handle).await.unwrap();
    let reply = admin.call(json!({"id": 1, "op": "config.get"})).await;
    let body = &reply["ok"];
    assert_eq!(body["seq"], 0);
    assert_eq!(body["generations"], json!([]));
    assert_eq!(
        body["config"]["identities"]["alice"],
        json!({"remotes": ["^0.0.0.0:1$"]}),
        "{reply}"
    );
    let text = reply.to_string();
    for withheld in ["ssh-ed25519", "\"keys\"", "\"admin\"", "not_after"] {
        // The reply is not printed: a failure here means it holds what must not be logged.
        assert!(!text.contains(withheld), "config.get holds {withheld}");
    }
    let described = admin.call(json!({"id": 2, "op": "describe"})).await;
    assert_eq!(described["ok"]["config"]["hash"], body["hash"]);
}

/// 0015 §9: every session and op is audited with identity and fingerprint, in a file only its
/// owner reads, and `audit.get` pages through it by cursor.
#[tokio::test]
async fn audit_get_returns_entries_after_a_cursor() {
    let node = node("audit", &people());
    let (handle, _, _stop) = login(options(&node, true), alice()).await;
    let mut admin = Admin::open(&handle).await.unwrap();
    admin.call(json!({"id": 1, "op": "describe"})).await;
    admin.call(json!({"id": 2, "op": "plan"})).await;
    let reply = admin.call(json!({"id": 3, "op": "audit.get"})).await;
    let entries = reply["ok"]["entries"].as_array().unwrap().clone();
    let ops: Vec<_> = entries
        .iter()
        .map(|e| (e["op"].as_str().unwrap(), e["result"].as_str().unwrap()))
        .collect();
    assert_eq!(
        ops[..3],
        [("open", "ok"), ("describe", "ok"), ("plan", "invalid")],
        "{reply}"
    );
    for entry in &entries {
        assert_eq!(entry["identity"], "alice");
        assert_eq!(entry["fingerprint"], alice().fingerprint);
        assert_eq!(entry["role"], "reader");
        assert!(
            entry["time"].is_string() && entry["pq"].is_boolean(),
            "{entry}"
        );
    }
    let after = entries[1]["seq"].clone();
    let rest = admin
        .call(json!({"id": 4, "op": "audit.get", "after": after, "limit": 1}))
        .await;
    assert_eq!(rest["ok"]["entries"].as_array().unwrap().len(), 1);
    assert_eq!(rest["ok"]["entries"][0]["op"], "plan", "{rest}");
    assert_eq!(rest["ok"]["more"], true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&node.audit).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[tokio::test]
async fn watch_streams_sessions_and_reloads_and_is_capped_at_one() {
    let node = node("watch", &people());
    let (handle, _, _stop) = login(options(&node, true), alice()).await;
    let mut watch = Admin::open(&handle).await.unwrap();
    let reply = watch.call(json!({"id": 1, "op": "watch"})).await;
    assert_eq!(reply, json!({"id": 1, "ok": {}}));
    let mut second = Admin::open(&handle).await.unwrap();
    let refused = second.call(json!({"id": 2, "op": "watch"})).await;
    assert_eq!(refused["error"]["Code"], "limit", "{refused}");

    let (other, _, _stop) = login(options(&node, true), ci()).await;
    // The refused watch is itself a limit hit.
    assert_eq!(watch.next().await.unwrap()["event"]["kind"], "limit");
    let up = watch.next().await.unwrap();
    assert_eq!(up["id"], 1);
    assert_eq!(up["event"]["kind"], "session-up", "{up}");
    assert_eq!(up["event"]["identity"], "ci");
    drop(other);
    let down = watch.next().await.unwrap();
    assert_eq!(down["event"]["kind"], "session-down", "{down}");

    let mut changed = people();
    changed["ci"]["remotes"] = json!(["^a:1$"]);
    node.file.rewrite(&changed.to_string());
    node.ids.reload().unwrap();
    let config = watch.next().await.unwrap();
    assert_eq!(config["event"]["kind"], "config", "{config}");
    assert!(
        config["event"]["hash"]
            .as_str()
            .unwrap()
            .starts_with("sha256:")
    );
}

/// 0015 §2: the grant is read live: once a reload removes it, the admin channel closes.
#[tokio::test]
async fn a_grant_removed_by_a_reload_closes_the_channel() {
    let node = node("revoke", &people());
    let (handle, _, _stop) = login(options(&node, true), alice()).await;
    let mut admin = Admin::open(&handle).await.unwrap();
    admin.call(json!({"id": 1, "op": "describe"})).await;
    let mut changed = people();
    changed["alice"].as_object_mut().unwrap().remove("admin");
    node.file.rewrite(&changed.to_string());
    node.ids.reload().unwrap();
    assert_eq!(admin.next().await, None);
    assert!(Admin::open(&handle).await.is_err());
}

/// 0015 §4: a request that is not one is `invalid`; a frame over 1 MiB closes the channel.
#[tokio::test]
async fn bad_requests_are_invalid_and_an_oversized_frame_closes() {
    let node = node("bad", &people());
    let (handle, _, _stop) = login(options(&node, true), alice()).await;
    let mut admin = Admin::open(&handle).await.unwrap();
    for request in [json!({"id": 1, "op": "reboot"}), json!({"id": 1})] {
        let reply = admin.call(request).await;
        assert_eq!(reply["error"]["Code"], "invalid", "{reply}");
        assert_eq!(reply["id"], 1);
    }
    admin.0.write_u32(MAX_FRAME as u32 + 1).await.unwrap();
    admin.0.flush().await.unwrap();
    assert_eq!(admin.next().await, None);
}

/// 0015 §3: a started server adds its listen addresses, VPN pool and offered networks, never
/// a key.
#[tokio::test]
async fn describe_reports_listeners_and_networks() {
    let node = node("networks", &people());
    let (offers, _opener, _attached) = crate::offer_flows::tests::offering(&[], 4);
    node.hub.serving(
        vec!["127.0.0.1:443".into()],
        Some(["100.99.0.0/16".into(), "fd00:99::/48".into()]),
        Some(Arc::new(offers)),
    );
    let _client = node.hub.presence(9, Some("laptop"), true);
    let (handle, _, _stop) = login(options(&node, true), alice()).await;
    let mut admin = Admin::open(&handle).await.unwrap();
    let info = admin.call(json!({"id": 1, "op": "describe"})).await["ok"].take();
    assert_eq!(info["listen"], json!(["127.0.0.1:443"]), "{info}");
    assert_eq!(
        info["networks"],
        json!([
            {"kind": "vpn-pool", "cidr": "100.99.0.0/16", "clients": 1},
            {"kind": "vpn-pool", "cidr": "fd00:99::/48", "clients": 1},
            {"kind": "offer", "cidr": "10.8.0.0/16", "by": "lab"},
        ]),
        "{info}"
    );
}

/// 0015 §2: a grant that is expired, or never expires, is warned about; others are not.
#[test]
fn grants_without_a_live_end_are_warned_about() {
    let node = node("warnings", &people());
    let warnings = node.hub.grant_warnings(jiff::Timestamp::now());
    assert_eq!(
        warnings,
        [
            "admin identity alice: the grant has no not_after",
            "admin identity phone: the grant expired at 2020-01-01T00:00:00Z",
        ]
    );
}

/// 0015 §10, layer 8: the first admin session from an address is called out.
#[tokio::test]
async fn an_admin_session_from_a_new_address_is_logged_once() {
    let node = node("address", &people());
    let (log, lines) = crate::session::tests::captured();
    let mut stops = Vec::new();
    for _ in 0..2 {
        let options = Options {
            log: log.clone(),
            ..options(&node, true)
        };
        let (handle, _, stop) = login(options, alice()).await;
        stops.push((handle, stop));
    }
    let lines = lines.lock().unwrap().clone();
    let new: Vec<_> = lines
        .iter()
        .filter(|l| l.contains("admin session from an address not seen before"))
        .collect();
    assert_eq!(new.len(), 1, "{lines:#?}");
    assert!(
        new[0].contains("alice") && new[0].contains("127.0.0.1"),
        "{new:?}"
    );
}
