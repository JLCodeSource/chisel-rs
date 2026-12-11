//! What the example's end-to-end tests share: a started server and a raw SSH client over its
//! websocket.

// Each test file uses its own part of this.
#![allow(dead_code)]

use std::sync::Arc;

use chisel_server::{Config, Server};
use russh::client;
use russh::keys::PublicKeyOrCertificate;
use russh::server::GlobalRequestReply;
use serde_json::{Value, json};
use tokio::net::TcpStream;

pub const DOMAIN: &str = "example.org";

pub struct Client;

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(&mut self, _: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

pub async fn start(config: Config) -> Server {
    let server = Server::new(config).expect("starts");
    server.start("127.0.0.1", "0").await.expect("listens");
    server
}

/// An SSH session on `server` that has not authenticated yet.
pub async fn dial(server: &Server) -> client::Handle<Client> {
    let addr = server.local_addr().expect("listening");
    let tcp = TcpStream::connect(addr).await.unwrap();
    let ws = chisel_tunnel::ws_upgrade(tcp, &addr.to_string(), "/", &[], 0)
        .await
        .unwrap();
    client::connect_stream(Arc::new(client::Config::default()), ws, Client)
        .await
        .unwrap()
}

/// A started server with the example registered; `settings` are the example's.
pub async fn serve(enabled: bool, settings: Value, tune: impl FnOnce(&mut Config)) -> Server {
    let mut config = Config::default();
    config.extended = true;
    config.extension_domain = DOMAIN.into();
    chisel_ext_example::register(&mut config);
    if enabled {
        config.enabled_extensions = vec!["example".into()];
    }
    config.extension_settings.insert("example".into(), settings);
    tune(&mut config);
    start(config).await
}

pub async fn connect(server: &Server) -> client::Handle<Client> {
    let mut handle = dial(server).await;
    assert!(
        handle
            .authenticate_password("", &chisel_test_keys::password())
            .await
            .unwrap()
            .success()
    );
    handle
}

pub fn config_with(offer: Value) -> Vec<u8> {
    json!({"Version": "v", "Remotes": null,
           "ChiselRsExtensions": {"V": 1, "Offer": offer}})
    .to_string()
    .into_bytes()
}

/// The `ChiselRsExtensions` object of the `config` reply.
pub async fn configure(handle: &client::Handle<Client>, offer: Value) -> Value {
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

pub async fn echo(
    handle: &client::Handle<Client>,
    name: &str,
    payload: &[u8],
) -> GlobalRequestReply {
    handle.global_request(name, payload).await.unwrap()
}

pub fn failed(reply: &GlobalRequestReply) -> bool {
    matches!(reply, GlobalRequestReply::Failure(_))
}
