//! One-command chains (decision 0012): `Config.chain` lists jump hops, and each next hop's
//! WebSocket and SSH session runs inside an ordinary `chisel` channel of the hop before it.
//! Every server here is an embedded, plain chisel server: nothing about a chain needs a
//! chisel-rs server.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chisel_client::{Client, Config, Error, Hop};
use chisel_core::log::{LogSink, Record};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

const LONG: Duration = Duration::from_secs(10);

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Every line a handle logs.
fn capture() -> (LogSink, Arc<Mutex<Vec<String>>>) {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let sink_lines = lines.clone();
    let sink = LogSink::new(move |record: &Record<'_>| {
        sink_lines.lock().unwrap().push(record.line());
    });
    (sink, lines)
}

/// A plain embedded server on a free port.
async fn server(seed: &str) -> chisel_server::Server {
    logged_server(seed, None).await
}

/// A plain embedded server on a free port, logging to `sink`.
async fn logged_server(seed: &str, sink: Option<LogSink>) -> chisel_server::Server {
    let mut config = chisel_server::Config::default();
    config.key_seed = seed.into();
    config.log = sink;
    let server = chisel_server::Server::new(config).unwrap();
    server.start("127.0.0.1", "0").await.unwrap();
    server
}

fn url(server: &chisel_server::Server) -> String {
    format!("127.0.0.1:{}", server.local_addr().unwrap().port())
}

fn hop(server: &chisel_server::Server) -> Hop {
    let mut hop = Hop::default();
    hop.server = url(server);
    hop
}

/// A TCP echo server; returns its port.
async fn echo() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut conn, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = conn.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    port
}

/// A client of `last` through `jumps`, forwarding a free local port to an echo server.
async fn chained(jumps: &[&chisel_server::Server], last: &chisel_server::Server) -> (Config, u16) {
    let local = free_port();
    let mut config = Config::default();
    config.extended = true;
    config.server = url(last);
    config.chain = jumps.iter().map(|s| hop(s)).collect();
    config.remotes = vec![format!("127.0.0.1:{local}:127.0.0.1:{}", echo().await)];
    config.min_retry_interval = Duration::from_millis(100);
    (config, local)
}

async fn round_trip(local: u16) {
    let mut conn = TcpStream::connect(("127.0.0.1", local)).await.unwrap();
    conn.write_all(b"through the chain").await.unwrap();
    let mut got = [0; 17];
    timeout(LONG, conn.read_exact(&mut got))
        .await
        .expect("echo stalled")
        .unwrap();
    assert_eq!(&got, b"through the chain");
}

/// Decision 0012 §3: a chain is a chisel-rs extension, valid only with `extended`.
#[test]
fn a_chain_needs_extended() {
    let mut config = Config::default();
    config.server = "127.0.0.1:1".into();
    config.chain = vec![{
        let mut h = Hop::default();
        h.server = "127.0.0.1:2".into();
        h
    }];
    let err = Client::new(config).unwrap_err();
    assert!(matches!(err, Error::NeedsExtended(_)), "{err:?}");
    assert_eq!(err.to_string(), "chain requires extended");
}

/// Each hop is checked like the top-level settings, and the error names the hop.
#[test]
fn a_bad_hop_is_a_chain_error_naming_the_hop() {
    let mut config = Config::default();
    config.extended = true;
    config.server = "127.0.0.1:1".into();
    let mut good = Hop::default();
    good.server = "127.0.0.1:2".into();
    let mut bad = Hop::default();
    bad.server = "127.0.0.1:3".into();
    bad.auth = "nocolon".into();
    config.chain = vec![good, bad];
    let err = Client::new(config).unwrap_err();
    match &err {
        Error::Chain { hop, source } => {
            assert_eq!(*hop, 2);
            assert!(matches!(**source, Error::Auth(_)), "{source:?}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        err.to_string(),
        "chain hop 2: invalid auth string, expected <user>:<pass>"
    );
}

#[tokio::test]
async fn two_hops_tunnel_through_both_servers() {
    let a = server("chain-a").await;
    let b = server("chain-b").await;
    let (config, local) = chained(&[&a], &b).await;
    let client = Client::new(config).unwrap();
    client.start().await.unwrap();
    assert!(timeout(LONG, client.ready()).await.expect("connects"));
    round_trip(local).await;
}

#[tokio::test]
async fn three_hops_tunnel_through_every_server() {
    let a = server("chain-a").await;
    let b = server("chain-b").await;
    let c = server("chain-c").await;
    let (config, local) = chained(&[&a, &b], &c).await;
    let client = Client::new(config).unwrap();
    client.start().await.unwrap();
    assert!(timeout(LONG, client.ready()).await.expect("connects"));
    round_trip(local).await;
}

/// The jump hops really carry the last one: with hop 1's server gone, the last hop (reachable
/// directly on loopback) is never connected.
#[tokio::test]
async fn the_last_hop_is_reached_only_through_the_jump_hop() {
    let a = server("chain-a").await;
    let b = server("chain-b").await;
    let (config, _) = chained(&[&a], &b).await;
    a.close();
    let _ = a.wait().await;
    let client = Client::new(config).unwrap();
    client.start().await.unwrap();
    assert!(
        timeout(Duration::from_secs(1), client.ready())
            .await
            .is_err(),
        "connected to the last hop without its jump hop"
    );
}

/// Decision 0012 §2: a jump hop declares `stdio:<next hop>` in `config`, so its server checks
/// the jump against the user's ACL at once and shows it in its `Open` line.
#[tokio::test]
async fn a_jump_hop_declares_the_next_hop_as_a_stdio_remote() {
    let (sink, lines) = capture();
    let a = logged_server("chain-a", Some(sink)).await;
    let b = server("chain-b").await;
    let (config, _) = chained(&[&a], &b).await;
    let client = Client::new(config).unwrap();
    client.start().await.unwrap();
    assert!(timeout(LONG, client.ready()).await.expect("connects"));
    let want = format!("remotes=stdio:{})", url(&b));
    let lines = lines.lock().unwrap();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("Open (") && l.contains(&want)),
        "no Open line with {want}: {lines:#?}"
    );
}

/// Decision 0012 §5: a jump hop logs under `hop#k(host:port)`, and the last hop logs exactly
/// the lines a single client does.
#[tokio::test]
async fn jump_hops_log_under_their_hop_and_the_last_hop_as_a_client() {
    let a = server("chain-a").await;
    let b = server("chain-b").await;
    let (mut config, _) = chained(&[&a], &b).await;
    let (sink, lines) = capture();
    config.log = Some(sink);
    let client = Client::new(config).unwrap();
    client.start().await.unwrap();
    assert!(timeout(LONG, client.ready()).await.expect("connects"));
    let (a, b) = (url(&a), url(&b));
    let lines = lines.lock().unwrap();
    let has = |want: &str| lines.iter().any(|l| l.starts_with(want));
    for want in [
        format!("client: Chain: {a} -> {b}"),
        format!("client: hop#1({a}): Connecting to ws://{a}"),
        format!("client: hop#1({a}): Connected (Latency"),
        format!("client: Connecting to ws://{b} via hop#1"),
        "client: Connected (Latency".to_string(),
    ] {
        assert!(has(&want), "no line starting {want:?}: {lines:#?}");
    }
}
