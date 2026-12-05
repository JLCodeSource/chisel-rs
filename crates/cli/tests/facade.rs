//! The public embedding API (decision 0004): `chisel_rs::server` and `chisel_rs::client`
//! re-export the handles, and an embedded server and client tunnel end to end.

use std::time::Duration;

use chisel_rs::{client, server};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::timeout;

/// Decision 0005 §7: an embedder sees what its client agreed; nothing before connecting.
#[test]
fn the_client_reports_its_extensions() {
    let mut config = client::Config::default();
    config.server = "127.0.0.1:1".into();
    config.extended = true;
    let client = client::Client::new(config).unwrap();
    let agreed: Option<client::Extensions> = client.extensions();
    assert_eq!(agreed, None);
}

#[test]
fn the_version_is_the_binarys() {
    assert!(!chisel_rs::VERSION.is_empty());
}

#[tokio::test]
async fn an_embedded_client_tunnels_through_an_embedded_server() {
    let echo = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let echo_addr = echo.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut conn, _) = echo.accept().await.unwrap();
        let mut buf = [0; 5];
        conn.read_exact(&mut buf).await.unwrap();
        conn.write_all(&buf).await.unwrap();
    });

    let mut config = server::Config::default();
    config.key_seed = "facade".into();
    let server = server::Server::new(config).unwrap();
    server.start("127.0.0.1", "0").await.unwrap();
    server.add_user("me", "secret", &[""]).unwrap();

    let local = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut config = client::Config::default();
    config.server = format!("http://{}", server.local_addr().unwrap());
    config.fingerprint = server.fingerprint().to_owned();
    config.auth = "me:secret".into();
    config.remotes = vec![format!("127.0.0.1:{local}:{echo_addr}")];
    let client = client::Client::new(config).unwrap();
    client.start().await.unwrap();
    assert!(
        timeout(Duration::from_secs(10), client.ready())
            .await
            .unwrap()
    );

    let mut conn = tokio::net::TcpStream::connect(("127.0.0.1", local))
        .await
        .unwrap();
    conn.write_all(b"hello").await.unwrap();
    let mut buf = [0; 5];
    timeout(Duration::from_secs(10), conn.read_exact(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&buf, b"hello");

    client.close();
    client.wait().await.unwrap();
    server.shutdown();
    server.wait().await.unwrap();
}
