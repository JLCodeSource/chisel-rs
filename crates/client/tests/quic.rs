//! The QUIC data path, slice 1 (decision 0008, amendment 1; crs-10g.10): an extended pair
//! with `quic` on attaches a QUIC connection to the SSH session through the `quic-endpoint`
//! request, and anything short of that stays on the websocket path.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chisel_client::{Client, Config};
use chisel_core::log::LogSink;
use tokio::time::{sleep, timeout};

const LONG: Duration = Duration::from_secs(10);
const DOMAIN: &str = "chisel.test";

type Lines = Arc<Mutex<Vec<String>>>;

fn capture() -> (LogSink, Lines) {
    let lines: Lines = Arc::default();
    let to = lines.clone();
    (
        LogSink::new(move |r| to.lock().unwrap().push(r.line())),
        lines,
    )
}

fn said(lines: &Lines, text: &str) -> bool {
    lines.lock().unwrap().iter().any(|l| l.contains(text))
}

/// Waits for a log line to appear.
async fn hears(lines: &Lines, text: &str) -> bool {
    timeout(LONG, async {
        while !said(lines, text) {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .is_ok()
}

struct Pair {
    client: Client,
    client_log: Lines,
    server_log: Lines,
    server: chisel_server::Server,
}

struct Setup {
    server_quic: bool,
    client_quic: bool,
    require_pq: bool,
    advertise: &'static str,
}

impl Default for Setup {
    fn default() -> Self {
        Setup {
            server_quic: true,
            client_quic: true,
            require_pq: false,
            advertise: "",
        }
    }
}

async fn connected(setup: Setup) -> Pair {
    let (server_sink, server_log) = capture();
    let (client_sink, client_log) = capture();
    let mut sconfig = chisel_server::Config::default();
    sconfig.key_seed = "quic-test".into();
    sconfig.extended = true;
    sconfig.extension_domain = DOMAIN.into();
    sconfig.quic = setup.server_quic;
    sconfig.quic_advertise = setup.advertise.into();
    sconfig.require_pq = setup.require_pq;
    sconfig.verbose = true;
    sconfig.log = Some(server_sink);
    let server = chisel_server::Server::new(sconfig).unwrap();
    server.start("127.0.0.1", "0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    let mut config = Config::default();
    config.server = format!("http://127.0.0.1:{port}");
    config.extended = true;
    config.quic = setup.client_quic;
    config.require_pq = setup.require_pq;
    config.log = Some(client_sink);
    config.max_retry_count = Some(0);
    config.fingerprint = server.fingerprint().to_owned();
    let client = Client::new(config).unwrap();
    client.start().await.unwrap();
    assert!(timeout(LONG, client.ready()).await.unwrap());
    Pair {
        client,
        client_log,
        server_log,
        server,
    }
}

#[tokio::test]
async fn an_extended_pair_with_quic_attaches_a_quic_connection() {
    let p = connected(Setup::default()).await;
    let port = p.server.local_addr().unwrap().port();
    assert!(
        hears(
            &p.client_log,
            &format!("QUIC data path: connected to 127.0.0.1:{port}")
        )
        .await,
        "{:?}",
        p.client_log.lock().unwrap()
    );
    assert!(
        hears(&p.server_log, "QUIC attached from 127.0.0.1:").await,
        "{:?}",
        p.server_log.lock().unwrap()
    );
}

#[tokio::test]
async fn the_hybrid_groups_alone_still_attach_with_require_pq() {
    let p = connected(Setup {
        require_pq: true,
        ..Setup::default()
    })
    .await;
    assert!(hears(&p.server_log, "QUIC attached from").await);
    assert!(hears(&p.client_log, "QUIC data path: connected to").await);
}

#[tokio::test]
async fn a_server_without_quic_leaves_a_client_that_asks_on_the_websocket_path() {
    let p = connected(Setup {
        server_quic: false,
        ..Setup::default()
    })
    .await;
    sleep(Duration::from_millis(500)).await;
    assert!(!said(&p.client_log, "QUIC data path"));
    assert!(!said(&p.server_log, "QUIC attached"));
    assert!(p.client.negotiated().is_some(), "the session is fine");
}

#[tokio::test]
async fn a_client_that_does_not_ask_is_never_offered_quic() {
    let p = connected(Setup {
        client_quic: false,
        ..Setup::default()
    })
    .await;
    sleep(Duration::from_millis(500)).await;
    assert!(!said(&p.client_log, "QUIC"));
    assert!(!said(&p.server_log, "QUIC attached"));
}

#[tokio::test]
async fn an_endpoint_nothing_answers_at_falls_back_to_the_websocket_path() {
    let p = connected(Setup {
        advertise: "127.0.0.1:9",
        ..Setup::default()
    })
    .await;
    assert!(
        hears(&p.client_log, "QUIC unavailable (").await,
        "{:?}",
        p.client_log.lock().unwrap()
    );
    assert!(said(&p.client_log, "using the websocket path"));
    assert!(p.client.negotiated().is_some(), "the session stays up");
}

#[tokio::test]
async fn the_quic_connection_ends_with_its_session() {
    let p = connected(Setup::default()).await;
    assert!(hears(&p.server_log, "QUIC attached from").await);
    p.client.close();
    timeout(LONG, p.client.wait()).await.unwrap().unwrap();
    assert!(
        hears(&p.server_log, "QUIC path closed with the session").await,
        "{:?}",
        p.server_log.lock().unwrap()
    );
}

/// The message of a refused setting: `new` must have failed.
fn refusal<T>(result: Result<T, impl std::fmt::Display>) -> String {
    match result {
        Ok(_) => panic!("the setting was accepted"),
        Err(e) => e.to_string(),
    }
}

#[tokio::test]
async fn quic_is_an_extension_setting_that_needs_the_extension_domain() {
    let mut config = Config::default();
    config.server = "http://127.0.0.1:1".into();
    config.quic = true;
    assert!(refusal(Client::new(config)).contains("quic requires extended"));

    let mut sconfig = chisel_server::Config::default();
    sconfig.quic = true;
    assert!(refusal(chisel_server::Server::new(sconfig)).contains("quic requires extended"));

    let mut sconfig = chisel_server::Config::default();
    sconfig.extended = true;
    sconfig.quic = true;
    assert!(
        refusal(chisel_server::Server::new(sconfig)).contains("quic requires extension_domain")
    );
}
