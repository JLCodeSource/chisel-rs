#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! CHISEL PATCH 17: `server::Handler::kex_done` tells the server which algorithms were agreed.

use std::sync::{Arc, Mutex};

use russh::keys::PublicKeyOrCertificate;
use russh::*;
use ssh_key::PrivateKey;

struct TestServer(Arc<Mutex<Vec<String>>>);

impl server::Handler for TestServer {
    type Error = russh::Error;

    async fn kex_done(
        &mut self,
        names: &Names,
        _session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.0.lock().unwrap().push(names.kex.as_ref().to_owned());
        Ok(())
    }
}

struct TestClient(Arc<Mutex<Vec<String>>>);

impl client::Handler for TestClient {
    type Error = russh::Error;

    async fn check_server_key(&mut self, _: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        Ok(true)
    }

    async fn kex_done(
        &mut self,
        _secret: Option<&[u8]>,
        names: &Names,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        self.0.lock().unwrap().push(names.kex.as_ref().to_owned());
        Ok(())
    }
}

/// The server hears the same key exchange the client does, once, for the initial exchange.
#[tokio::test]
async fn the_server_is_told_the_agreed_key_exchange() {
    let mut config = server::Config::default();
    config.inactivity_timeout = None;
    config
        .keys
        .push(PrivateKey::random(&mut rand::rng(), ssh_key::Algorithm::Ed25519).unwrap());
    let seen_by_server = Arc::new(Mutex::new(Vec::new()));
    let seen_by_client = Arc::new(Mutex::new(Vec::new()));
    let (server_io, client_io) = tokio::io::duplex(64 * 1024);
    let handler = TestServer(seen_by_server.clone());
    tokio::spawn(async move {
        if let Ok(running) = server::run_stream(Arc::new(config), server_io, handler).await {
            let _ = running.await;
        }
    });
    let mut session = client::connect_stream(
        Arc::new(client::Config::default()),
        client_io,
        TestClient(seen_by_client.clone()),
    )
    .await
    .unwrap();
    session.authenticate_none("user").await.unwrap();
    let client_saw = seen_by_client.lock().unwrap().clone();
    assert_eq!(client_saw.len(), 1);
    assert_eq!(*seen_by_server.lock().unwrap(), client_saw);
}
