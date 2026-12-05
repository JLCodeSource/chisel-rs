//! Decision 0011 step 2, in process: an extended server with key identities, driven by a raw
//! SSH client that speaks the mapping requests and channels directly.

use std::sync::Arc;

use chisel_core::extensions::Negotiation;
use chisel_core::mappings::wire;
use russh::client;
use russh::keys::PrivateKeyWithHashAlg;
use russh::server::GlobalRequestReply;

use super::*;
use crate::identities::Identities;
use crate::identities::test_keys::*;
use crate::identities::tests::File;
use crate::session::Options;
use crate::session::tests::{Client, connect_ssh};

pub(super) const DOMAIN: &str = "jlcodesource.github.io";

/// `alice` may hold 8 mappings: reverse binds on 127.0.0.1:20000-60999 and forwards to
/// 127.0.0.0/8 ports 1024-65535. `ci` has no `mappings` permission.
pub(super) fn policy() -> serde_json::Value {
    serde_json::json!({
        "max": 8,
        "forward": [{"to": "127.0.0.0/8", "ports": "1024-65535"}],
        "reverse": [{"bind": "127.0.0.1", "ports": "20000-60999"}]
    })
}

pub(super) fn identities(tag: &str, alice_mappings: serde_json::Value) -> (File, Arc<Identities>) {
    let file = File::new(
        &format!("mappings-{tag}"),
        &serde_json::json!({
            "alice": {"keys": [alice().line], "mappings": alice_mappings},
            "ci": {"keys": [ci().line], "remotes": ["*"]},
        }),
    );
    let ids = Identities::load(file.path(), Arc::default(), crate::log::stderr()).unwrap();
    (file, Arc::new(ids))
}

pub(super) fn settings() -> Settings {
    Settings {
        max: 1024,
        allow_privileged: false,
        audit: None,
    }
}

/// An extended server with `ids`, the runtime domain and the mappings hub.
pub(super) fn options(ids: &Arc<Identities>, hub: Option<Arc<Hub>>) -> Options {
    Options {
        identities: Some(ids.clone()),
        extensions: Some(Negotiation {
            capabilities: vec![chisel_core::identities::CAPABILITY, wire::CAPABILITY],
            domain: Some(DOMAIN.into()),
        }),
        mappings: hub,
        ..Options::default()
    }
}

pub(super) async fn login(
    options: Options,
    key: &TestKey,
) -> (client::Handle<Client>, tokio::sync::oneshot::Sender<()>) {
    let (mut handle, stop) = connect_ssh(options).await;
    let auth = handle
        .authenticate_publickey("", PrivateKeyWithHashAlg::new(key.private.clone(), None))
        .await
        .unwrap();
    assert!(auth.success());
    (handle, stop)
}

/// A `config` with no remotes offering `identity` and `mappings`.
pub(super) fn offer() -> Vec<u8> {
    br#"{"Version":"v","Remotes":null,"ChiselRsExtensions":{"V":1,"Offer":{"identity":[1],"mappings":[1]}}}"#.to_vec()
}

/// The `ChiselRsExtensions` object of the config reply.
pub(super) async fn configure(handle: &client::Handle<Client>) -> serde_json::Value {
    match handle.global_request("config", &offer()).await.unwrap() {
        GlobalRequestReply::Success(payload) => {
            let mut v: serde_json::Value = serde_json::from_slice(&payload).unwrap();
            v["ChiselRsExtensions"].take()
        }
        other => panic!("config refused: {other:?}"),
    }
}

// --- negotiation (§2) -----------------------------------------------------------------------

#[tokio::test]
async fn a_key_identity_with_the_permission_agrees_mappings_and_gets_its_limits() {
    let (_file, ids) = identities("agree", policy());
    let hub = Arc::new(Hub::new(settings()));
    let (handle, _stop) = login(options(&ids, Some(hub)), alice()).await;
    let answer = configure(&handle).await;
    assert_eq!(
        answer["Accept"],
        serde_json::json!({"identity": 1, "mappings": 1})
    );
    assert_eq!(
        answer["Data"]["mappings"],
        serde_json::json!({"Max": 8, "Rate": "10/s"})
    );
    assert_eq!(answer["Domain"], DOMAIN);
}

#[tokio::test]
async fn an_identity_without_the_permission_does_not_agree_mappings() {
    let (_file, ids) = identities("no-permission", policy());
    let hub = Arc::new(Hub::new(settings()));
    let (handle, _stop) = login(options(&ids, Some(hub)), ci()).await;
    let answer = configure(&handle).await;
    assert_eq!(answer["Accept"], serde_json::json!({"identity": 1}));
    assert!(answer["Data"].get("mappings").is_none(), "{answer}");
}

/// `--no-mappings`: the server has no hub, and agrees nothing.
#[tokio::test]
async fn a_server_without_mappings_does_not_agree_them() {
    let (_file, ids) = identities("off", policy());
    let (handle, _stop) = login(options(&ids, None), alice()).await;
    let answer = configure(&handle).await;
    assert_eq!(answer["Accept"], serde_json::json!({"identity": 1}));
}

/// §6: password users do not get dynamic mappings.
#[tokio::test]
async fn a_password_session_does_not_agree_mappings() {
    let (_file, ids) = identities("password", policy());
    let users = Arc::new(crate::users::Users::default());
    let pass = password();
    users.upsert(chisel_core::users::User::allow_all("bob", &pass));
    let options = Options {
        users,
        ..options(&ids, Some(Arc::new(Hub::new(settings()))))
    };
    let (mut handle, _stop) = connect_ssh(options).await;
    assert!(
        handle
            .authenticate_password("bob", pass)
            .await
            .unwrap()
            .success()
    );
    let answer = configure(&handle).await;
    assert_eq!(answer["Accept"], serde_json::json!({}));
}
