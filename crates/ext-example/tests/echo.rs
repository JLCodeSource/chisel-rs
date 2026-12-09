//! Negotiation, the dispatch gate and the limits of the extension API (decision 0016 §3, §5;
//! crs-6thm), end to end: a real server with the example extension enabled, driven by a raw
//! SSH client that speaks the `config` offer, the echo request and the echo channel.
#![cfg(feature = "ext")]

use std::sync::Arc;
use std::time::{Duration, Instant};

use chisel_server::{Config, Server};
use russh::client;
use russh::keys::PublicKeyOrCertificate;
use russh::server::GlobalRequestReply;
use russh::{ChannelMsg, ChannelOpenFailure};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const DOMAIN: &str = "example.org";

struct Client;

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(&mut self, _: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

/// A started server with the example registered; `settings` are the example's.
async fn serve(enabled: bool, settings: Value, tune: impl FnOnce(&mut Config)) -> Server {
    let mut config = Config::default();
    config.extended = true;
    config.extension_domain = DOMAIN.into();
    chisel_ext_example::register(&mut config);
    if enabled {
        config.enabled_extensions = vec!["example".into()];
    }
    config.extension_settings.insert("example".into(), settings);
    tune(&mut config);
    let server = Server::new(config).expect("starts");
    server.start("127.0.0.1", "0").await.expect("listens");
    server
}

async fn connect(server: &Server) -> client::Handle<Client> {
    let addr = server.local_addr().expect("listening");
    let tcp = TcpStream::connect(addr).await.unwrap();
    let ws = chisel_tunnel::ws_upgrade(tcp, &addr.to_string(), "/", &[], 0)
        .await
        .unwrap();
    let mut handle = client::connect_stream(Arc::new(client::Config::default()), ws, Client)
        .await
        .unwrap();
    assert!(
        handle
            .authenticate_password("", &chisel_test_keys::password())
            .await
            .unwrap()
            .success()
    );
    handle
}

fn config_with(offer: Value) -> Vec<u8> {
    json!({"Version": "v", "Remotes": null,
           "ChiselRsExtensions": {"V": 1, "Offer": offer}})
    .to_string()
    .into_bytes()
}

/// The `ChiselRsExtensions` object of the `config` reply.
async fn configure(handle: &client::Handle<Client>, offer: Value) -> Value {
    match handle
        .global_request("config", &config_with(offer))
        .await
        .unwrap()
    {
        GlobalRequestReply::Success(payload) => {
            let mut v: Value = serde_json::from_slice(&payload).unwrap();
            v["ChiselRsExtensions"].take()
        }
        other => panic!("config refused: {other:?}"),
    }
}

async fn echo(handle: &client::Handle<Client>, name: &str, payload: &[u8]) -> GlobalRequestReply {
    handle.global_request(name, payload).await.unwrap()
}

fn failed(reply: &GlobalRequestReply) -> bool {
    matches!(reply, GlobalRequestReply::Failure(_))
}

// --- negotiation (§3) -----------------------------------------------------------------------

#[tokio::test]
async fn the_extension_agrees_the_highest_common_version_with_its_data() {
    let server = serve(true, json!({}), |_| {}).await;
    let handle = connect(&server).await;
    let answer = configure(&handle, json!({"example": [1, 2, 9]})).await;
    assert_eq!(answer["Accept"], json!({"example": 2}));
    assert_eq!(answer["Data"]["example"]["Greeting"], "hello anonymous");
    assert_eq!(answer["Domain"], DOMAIN);
}

#[tokio::test]
async fn an_extension_with_no_common_version_is_not_agreed() {
    let server = serve(true, json!({}), |_| {}).await;
    let handle = connect(&server).await;
    let answer = configure(&handle, json!({"example": [7]})).await;
    assert_eq!(answer["Accept"], json!({}));
}

#[tokio::test]
async fn an_extension_that_was_not_offered_is_not_agreed() {
    let server = serve(true, json!({}), |_| {}).await;
    let handle = connect(&server).await;
    assert_eq!(configure(&handle, json!({})).await["Accept"], json!({}));
}

#[tokio::test]
async fn a_registered_but_not_enabled_extension_is_not_agreed() {
    let server = serve(false, json!({}), |_| {}).await;
    let handle = connect(&server).await;
    let answer = configure(&handle, json!({"example": [1, 2]})).await;
    assert_eq!(answer["Accept"], json!({}));
}

#[tokio::test]
async fn an_extension_may_decline_a_session() {
    let server = serve(true, json!({"decline": "no grant"}), |_| {}).await;
    let handle = connect(&server).await;
    let answer = configure(&handle, json!({"example": [1, 2]})).await;
    assert_eq!(answer["Accept"], json!({}));
    assert!(answer["Data"].get("example").is_none(), "{answer}");
}

// --- the dispatch gate (§3) -----------------------------------------------------------------

#[tokio::test]
async fn an_agreed_extension_answers_its_request() {
    let server = serve(true, json!({}), |_| {}).await;
    let handle = connect(&server).await;
    configure(&handle, json!({"example": [1]})).await;
    match echo(&handle, "example-echo@example.org", b"hello").await {
        GlobalRequestReply::Success(payload) => assert_eq!(payload, b"hello"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_request_for_an_extension_that_was_not_agreed_is_refused_as_unknown() {
    let server = serve(true, json!({}), |_| {}).await;
    let handle = connect(&server).await;
    configure(&handle, json!({})).await;
    assert!(failed(
        &echo(&handle, "example-echo@example.org", b"x").await
    ));
}

#[tokio::test]
async fn a_request_with_another_domain_or_an_undeclared_name_is_refused() {
    let server = serve(true, json!({}), |_| {}).await;
    let handle = connect(&server).await;
    configure(&handle, json!({"example": [1]})).await;
    for name in [
        "example-echo@other.org",
        "example-echo",
        "example-nope@example.org",
        "config@example.org",
    ] {
        assert!(failed(&echo(&handle, name, b"x").await), "{name}");
    }
}

#[tokio::test]
async fn an_agreed_extension_echoes_on_its_channel() {
    let server = serve(true, json!({}), |_| {}).await;
    let handle = connect(&server).await;
    configure(&handle, json!({"example": [1]})).await;
    let channel = handle
        .channel_open_custom("example-stream@example.org", b"")
        .await
        .expect("opens");
    let mut stream = channel.into_stream();
    stream.write_all(b"ping").await.unwrap();
    let mut got = [0u8; 4];
    stream.read_exact(&mut got).await.unwrap();
    assert_eq!(&got, b"ping");
}

#[tokio::test]
async fn a_channel_for_an_extension_that_was_not_agreed_is_rejected_as_unknown() {
    let server = serve(true, json!({}), |_| {}).await;
    let handle = connect(&server).await;
    configure(&handle, json!({})).await;
    match handle
        .channel_open_custom("example-stream@example.org", b"")
        .await
    {
        // RFC 4254 §5.1: 3 is unknown channel type.
        Err(russh::Error::ChannelOpenFailure(ChannelOpenFailure::Other { code: 3, .. })) => {}
        other => panic!("{:?}", other.map(|_| ())),
    }
}

// --- limits (§5) ----------------------------------------------------------------------------

#[tokio::test]
async fn a_request_payload_over_the_cap_is_refused_and_one_at_the_cap_is_served() {
    let server = serve(true, json!({}), |_| {}).await;
    let handle = connect(&server).await;
    configure(&handle, json!({"example": [1]})).await;
    let cap = 64 * 1024;
    let at = vec![7u8; cap];
    match echo(&handle, "example-echo@example.org", &at).await {
        GlobalRequestReply::Success(p) => assert_eq!(p.len(), cap),
        other => panic!("{other:?}"),
    }
    let over = vec![7u8; cap + 1];
    assert!(failed(
        &echo(&handle, "example-echo@example.org", &over).await
    ));
}

#[tokio::test]
async fn a_session_may_hold_eight_channels_per_extension_and_the_ninth_is_refused() {
    let server = serve(true, json!({}), |_| {}).await;
    let handle = connect(&server).await;
    configure(&handle, json!({"example": [1]})).await;
    let mut open = Vec::new();
    for _ in 0..8 {
        open.push(
            handle
                .channel_open_custom("example-stream@example.org", b"")
                .await
                .expect("opens"),
        );
    }
    match handle
        .channel_open_custom("example-stream@example.org", b"")
        .await
    {
        // RFC 4254 §5.1: 4 is resource shortage.
        Err(russh::Error::ChannelOpenFailure(ChannelOpenFailure::Other { code: 4, .. })) => {}
        other => panic!("{:?}", other.map(|_| ())),
    }
    // A slot frees when a channel closes.
    let mut first = open.remove(0);
    first.eof().await.unwrap();
    while let Some(msg) = first.wait().await {
        if matches!(msg, ChannelMsg::Close) {
            break;
        }
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    handle
        .channel_open_custom("example-stream@example.org", b"")
        .await
        .expect("a freed slot opens again");
}

#[tokio::test]
async fn the_server_wide_channel_limit_applies_across_sessions() {
    let server = serve(true, json!({}), |c| c.extension_max_channels = 2).await;
    let mut handles = Vec::new();
    let mut open = Vec::new();
    for _ in 0..2 {
        let handle = connect(&server).await;
        configure(&handle, json!({"example": [1]})).await;
        open.push(
            handle
                .channel_open_custom("example-stream@example.org", b"")
                .await
                .expect("opens"),
        );
        handles.push(handle);
    }
    let third = connect(&server).await;
    configure(&third, json!({"example": [1]})).await;
    assert!(
        third
            .channel_open_custom("example-stream@example.org", b"")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_request_that_outlasts_the_deadline_fails_and_the_session_carries_on() {
    let server = serve(true, json!({"hang": true}), |c| {
        c.extension_request_timeout = Duration::from_millis(200);
    })
    .await;
    let handle = connect(&server).await;
    configure(&handle, json!({"example": [1]})).await;
    let started = Instant::now();
    assert!(failed(
        &echo(&handle, "example-echo@example.org", b"x").await
    ));
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    // The core's own requests still work.
    match echo(&handle, "ping", b"").await {
        GlobalRequestReply::Success(p) => assert_eq!(p, b"pong"),
        other => panic!("{other:?}"),
    }
}

// --- requirements (§3) ----------------------------------------------------------------------

/// An extension that needs the example agreed first, and has nothing else to say.
struct Needy;

impl chisel_core::ext::ServerExtension for Needy {
    fn capability(&self) -> chisel_core::ext::Capability {
        chisel_core::ext::Capability::new("needy", &[1])
    }
    fn requires(&self) -> Vec<&'static str> {
        vec!["example"]
    }
    fn init(&self, _: &Value) -> Result<(), chisel_core::ext::Error> {
        Ok(())
    }
}

#[tokio::test]
async fn an_extension_is_agreed_only_with_what_it_requires() {
    let server = serve(true, json!({}), |c| {
        c.extensions.push(Arc::new(Needy));
        // Named first: it still waits for the example.
        c.enabled_extensions.insert(0, "needy".into());
    })
    .await;
    let both = connect(&server).await;
    let answer = configure(&both, json!({"example": [1], "needy": [1]})).await;
    assert_eq!(answer["Accept"], json!({"example": 1, "needy": 1}));
    let alone = connect(&server).await;
    let answer = configure(&alone, json!({"needy": [1]})).await;
    assert_eq!(answer["Accept"], json!({}));
}
