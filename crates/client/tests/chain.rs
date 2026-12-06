//! One-command chains (decision 0012): `Config.chain` lists jump hops, and each next hop's
//! WebSocket and SSH session runs inside an ordinary `chisel` channel of the hop before it.
//! Every server here is an embedded, plain chisel server: nothing about a chain needs a
//! chisel-rs server.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chisel_client::{Client, Config, Error, Hop};
use chisel_core::log::{LogSink, Record};
use tokio::time::timeout;

mod common;
use common::{LONG, echo, free_port, round_trips};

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

/// The config of a client of `last` through `jumps`, forwarding `local` to an echo server.
async fn chain_config(
    jumps: &[&chisel_server::Server],
    last: &chisel_server::Server,
    local: u16,
) -> Config {
    let mut config = Config::default();
    config.extended = true;
    config.server = url(last);
    config.chain = jumps.iter().map(|s| hop(s)).collect();
    config.remotes = vec![format!("127.0.0.1:{local}:127.0.0.1:{}", echo().await)];
    config.min_retry_interval = Duration::from_millis(100);
    config
}

/// A client of `last` through `jumps` (not started), and the local port it forwards to an
/// echo server, with `configure` applied to its config. The port comes from `pick`, and another is picked while the client cannot
/// listen on it: nothing keeps a port free between picking it and the client binding it.
async fn chain_client_on(
    jumps: &[&chisel_server::Server],
    last: &chisel_server::Server,
    pick: &mut impl FnMut() -> u16,
    configure: impl Fn(&mut Config),
) -> (Client, u16) {
    for _ in 1..20 {
        let local = pick();
        let mut config = chain_config(jumps, last, local).await;
        configure(&mut config);
        match Client::new(config) {
            Err(Error::Remote(e)) if e.starts_with("Client cannot listen on") => continue,
            client => return (client.unwrap(), local),
        }
    }
    panic!("no local port the client could listen on")
}

/// A client of `last` through `jumps`, forwarding a free local port to an echo server.
async fn chain_client(
    jumps: &[&chisel_server::Server],
    last: &chisel_server::Server,
    configure: impl Fn(&mut Config),
) -> (Client, u16) {
    chain_client_on(jumps, last, &mut free_port, configure).await
}

/// A port that is free when it is picked can be taken before the client binds it (another
/// test's connection draws it as its ephemeral port; on Windows that is common), and the
/// client then cannot listen (crs-vj13). Such a port must not fail the test: another is picked.
#[tokio::test]
async fn a_port_taken_between_the_probe_and_the_client_is_picked_again() {
    let a = server("chain-a").await;
    let b = server("chain-b").await;
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut ports = vec![taken.local_addr().unwrap().port()].into_iter();
    let (client, local) = chain_client_on(
        &[&a],
        &b,
        &mut || ports.next().unwrap_or_else(free_port),
        |_| {},
    )
    .await;
    assert_ne!(local, taken.local_addr().unwrap().port());
    client.start().await.unwrap();
    assert!(timeout(LONG, client.ready()).await.expect("connects"));
    assert!(round_trips(local).await, "no round trip through the chain");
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
    assert!(matches!(err, Error::Extension(_)), "{err:?}");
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
    let (client, local) = chain_client(&[&a], &b, |_| {}).await;
    client.start().await.unwrap();
    assert!(timeout(LONG, client.ready()).await.expect("connects"));
    assert!(round_trips(local).await, "no round trip through the chain");
}

#[tokio::test]
async fn three_hops_tunnel_through_every_server() {
    let a = server("chain-a").await;
    let b = server("chain-b").await;
    let c = server("chain-c").await;
    let (client, local) = chain_client(&[&a, &b], &c, |_| {}).await;
    client.start().await.unwrap();
    assert!(timeout(LONG, client.ready()).await.expect("connects"));
    assert!(round_trips(local).await, "no round trip through the chain");
}

/// The jump hops really carry the last one: with hop 1's server gone, the last hop (reachable
/// directly on loopback) is never connected.
#[tokio::test]
async fn the_last_hop_is_reached_only_through_the_jump_hop() {
    let a = server("chain-a").await;
    let b = server("chain-b").await;
    let (client, _) = chain_client(&[&a], &b, |_| {}).await;
    a.close();
    let _ = a.wait().await;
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
    let (client, _) = chain_client(&[&a], &b, |_| {}).await;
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
    let (sink, lines) = capture();
    let (client, _) = chain_client(&[&a], &b, |c| c.log = Some(sink.clone())).await;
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

/// An embedded server in extension mode, with a wire-name domain.
async fn extended_server(seed: &str, domain: &str) -> chisel_server::Server {
    let mut config = chisel_server::Config::default();
    config.key_seed = seed.into();
    config.extended = true;
    config.extension_domain = domain.into();
    let server = chisel_server::Server::new(config).unwrap();
    server.start("127.0.0.1", "0").await.unwrap();
    server
}

/// Decision 0012 §3: an extended chain client offers extensions on every hop, each hop
/// negotiates on its own, and `Client::extensions` reports the last hop's agreement. Here
/// only one of the two servers is extended (with a domain, which the client adopts from its
/// answer), in each order.
#[tokio::test]
async fn every_hop_negotiates_and_extensions_are_the_last_hops() {
    const DOMAIN: &str = "jlcodesource.github.io";
    const DECLINED: &str = "Server did not negotiate extensions (Go chisel, or chisel-rs without --extended): compatible mode";
    const NONE_AGREED: &str = "Server accepted no extensions: compatible mode";
    for jump_extended in [true, false] {
        let (a, b) = if jump_extended {
            (
                extended_server("chain-a", DOMAIN).await,
                server("chain-b").await,
            )
        } else {
            (
                server("chain-a").await,
                extended_server("chain-b", DOMAIN).await,
            )
        };
        let (sink, lines) = capture();
        let (client, _) = chain_client(&[&a], &b, |c| c.log = Some(sink.clone())).await;
        client.start().await.unwrap();
        assert!(timeout(LONG, client.ready()).await.expect("connects"));
        let agreed = client.extensions().expect("connected");
        let (jump_says, last_says, last_domain) = if jump_extended {
            (NONE_AGREED, DECLINED, None)
        } else {
            (DECLINED, NONE_AGREED, Some(DOMAIN))
        };
        assert_eq!(
            agreed.domain(),
            last_domain,
            "jump extended: {jump_extended}"
        );
        let lines = lines.lock().unwrap();
        for want in [
            format!("client: hop#1({}): {jump_says}", url(&a)),
            format!("client: {last_says}"),
        ] {
            assert!(lines.contains(&want), "no line {want:?}: {lines:#?}");
        }
    }
}

/// Decision 0005 §7 with a chain: `Client::extensions` is `None` until the last hop is
/// connected, even when a jump hop has already negotiated.
#[tokio::test]
async fn extensions_stay_unset_while_only_a_jump_hop_is_up() {
    let a = extended_server("chain-a", "jlcodesource.github.io").await;
    let b = server("chain-b").await;
    let (sink, lines) = capture();
    let (client, _) = chain_client(&[&a], &b, |c| c.log = Some(sink.clone())).await;
    b.close();
    let _ = b.wait().await;
    client.start().await.unwrap();
    let jump_up = format!("client: hop#1({}): Connected", url(&a));
    timeout(LONG, async {
        while !lines
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.starts_with(&jump_up))
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the jump hop connects");
    assert_eq!(client.extensions(), None, "the last hop is not connected");
}
