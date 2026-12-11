//! What the example's end-to-end tests share: a started server and a raw SSH client over its
//! websocket.

use std::sync::Arc;

use chisel_server::{Config, Server};
use russh::client;
use russh::keys::PublicKeyOrCertificate;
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
