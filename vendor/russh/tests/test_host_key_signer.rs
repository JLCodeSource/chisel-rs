#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! CHISEL PATCH 14: `server::Config::host_key_signer` signs the key exchange hash.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use russh::keys::PublicKeyOrCertificate;
use russh::*;
use ssh_key::PrivateKey;

struct TestServer;

impl server::Handler for TestServer {
    type Error = russh::Error;
}

struct TestClient;

impl client::Handler for TestClient {
    type Error = russh::Error;

    async fn check_server_key(&mut self, _: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

/// Runs one key exchange against a server using `signer`; `Ok` once the client accepted it.
async fn handshake(signer: Arc<server::HostKeySigner>) -> Result<(), russh::Error> {
    let mut config = server::Config::default();
    config.inactivity_timeout = None;
    config
        .keys
        .push(PrivateKey::random(&mut rand::rng(), ssh_key::Algorithm::Ed25519).unwrap());
    config.host_key_signer = Some(signer);
    let (server_io, client_io) = tokio::io::duplex(64 * 1024);
    tokio::spawn(async move {
        if let Ok(running) = server::run_stream(Arc::new(config), server_io, TestServer).await {
            let _ = running.await;
        }
    });
    let mut session =
        client::connect_stream(Arc::new(client::Config::default()), client_io, TestClient).await?;
    session.authenticate_none("user").await?;
    Ok(())
}

#[tokio::test]
async fn a_signer_returning_none_leaves_signing_to_russh() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    handshake(Arc::new(move |_: &PrivateKey, _: &[u8]| {
        counted.fetch_add(1, Ordering::SeqCst);
        None
    }))
    .await
    .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn the_signers_signature_is_what_the_client_checks() {
    let bad = handshake(Arc::new(|key: &PrivateKey, _: &[u8]| {
        // A well-formed signature over the wrong data.
        let signature: ssh_key::Signature =
            signature::Signer::try_sign(key.key_data(), b"not the exchange hash").unwrap();
        Some(ssh_encoding::Encode::encode_vec(&signature).unwrap())
    }))
    .await;
    assert!(
        bad.is_err(),
        "client accepted a signature over the wrong data"
    );
}
