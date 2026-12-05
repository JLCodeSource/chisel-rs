//! Decision 0005 §2-§4 and §7, end to end: what `Client::extensions()` reports against an
//! embedded server, in each row of the §2 table and each wire-name domain case, and the
//! client's log line for it.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chisel_client::{Client, Config, Error, Extensions};
use chisel_core::log::LogSink;
use tokio::time::timeout;

const LONG: Duration = Duration::from_secs(10);
const DOMAIN: &str = "jlcodesource.github.io";

/// A side's settings: `--extended`, and its `--extension-domain` ("" for none).
#[derive(Clone, Copy)]
struct Side {
    extended: bool,
    domain: &'static str,
}

const PLAIN: Side = Side {
    extended: false,
    domain: "",
};
const EXTENDED: Side = Side {
    extended: true,
    domain: "",
};
const WITH_DOMAIN: Side = Side {
    extended: true,
    domain: DOMAIN,
};

/// Connect a client set up as `client` to a server set up as `server`; what it agreed, and
/// its log lines.
async fn negotiate(server: Side, client: Side) -> (Option<Extensions>, Vec<String>) {
    let mut config = chisel_server::Config::default();
    config.key_seed = "client-extensions-test".into();
    config.extended = server.extended;
    config.extension_domain = server.domain.into();
    let server = chisel_server::Server::new(config).unwrap();
    server.start("127.0.0.1", "0").await.unwrap();

    let lines = Arc::new(Mutex::new(Vec::new()));
    let sink = lines.clone();
    let mut config = Config::default();
    config.server = format!("127.0.0.1:{}", server.local_addr().unwrap().port());
    config.extended = client.extended;
    config.extension_domain = client.domain.into();
    config.log = Some(LogSink::new(move |r| {
        sink.lock().unwrap().push(r.line());
    }));
    let client = Client::new(config).unwrap();
    assert_eq!(client.extensions(), None, "not connected yet");
    client.start().await.unwrap();
    assert!(timeout(LONG, client.ready()).await.expect("connects"));
    let agreed = client.extensions();
    client.close();
    timeout(LONG, client.wait()).await.unwrap().unwrap();
    server.close();
    let lines = lines.lock().unwrap().clone();
    (agreed, lines)
}

fn logged(lines: &[String], line: &str) -> bool {
    lines.iter().any(|l| l == line)
}

/// §2 row 1 and §5: a plain client against a plain server, nothing changes.
#[tokio::test]
async fn plain_client_and_plain_server_are_compatible() {
    let (agreed, lines) = negotiate(PLAIN, PLAIN).await;
    assert_eq!(agreed, Some(Extensions::default()));
    assert!(!lines.iter().any(|l| l.contains("xtension")), "{lines:?}");
}

/// §2 rows 2 and 3: an extended client against a server that does not negotiate (Go, or
/// chisel-rs without `--extended`) gets an empty reply, and says so.
#[tokio::test]
async fn extended_client_against_a_plain_server_is_compatible() {
    let (agreed, lines) = negotiate(PLAIN, WITH_DOMAIN).await;
    assert_eq!(agreed, Some(Extensions::default()));
    assert!(
        logged(
            &lines,
            "client: Server did not negotiate extensions (Go chisel, or chisel-rs without --extended): compatible mode"
        ),
        "{lines:?}"
    );
}

/// §2 row 4: both extended. With no extension implemented yet, nothing is agreed.
#[tokio::test]
async fn both_extended_agree_on_what_they_share() {
    let (agreed, lines) = negotiate(EXTENDED, EXTENDED).await;
    let agreed = agreed.unwrap();
    assert!(agreed.is_empty());
    assert_eq!(agreed.domain(), None);
    assert!(
        logged(
            &lines,
            "client: Server accepted no extensions: compatible mode"
        ),
        "{lines:?}"
    );
}

/// §2 row 5: a plain client against an extended server gets no payload.
#[tokio::test]
async fn plain_client_against_an_extended_server_is_compatible() {
    let (agreed, lines) = negotiate(WITH_DOMAIN, PLAIN).await;
    assert_eq!(agreed, Some(Extensions::default()));
    assert!(!lines.iter().any(|l| l.contains("xtension")), "{lines:?}");
}

/// §4: the domain set on both sides.
#[tokio::test]
async fn domain_set_on_both_sides() {
    let (agreed, _) = negotiate(WITH_DOMAIN, WITH_DOMAIN).await;
    assert_eq!(agreed.unwrap().domain(), Some(DOMAIN));
}

/// §4: the domain set only on the server: the client takes it from the answer.
#[tokio::test]
async fn domain_set_only_on_the_server() {
    let (agreed, _) = negotiate(WITH_DOMAIN, EXTENDED).await;
    assert_eq!(agreed.unwrap().domain(), Some(DOMAIN));
}

/// §4: no domain anywhere: no wire names, and no built-in fallback.
#[tokio::test]
async fn domain_unset() {
    let (agreed, _) = negotiate(EXTENDED, EXTENDED).await;
    assert_eq!(agreed.unwrap().domain(), None);
}

/// §4: a client that pinned another domain drops it (and every wire-name extension), and
/// says why.
#[tokio::test]
async fn domain_pinned_by_the_client_must_match() {
    let pinned = Side {
        extended: true,
        domain: "example.org",
    };
    let (agreed, lines) = negotiate(WITH_DOMAIN, pinned).await;
    assert_eq!(agreed.unwrap().domain(), None);
    assert!(
        logged(
            &lines,
            "client: Server's extension domain (jlcodesource.github.io) is not --extension-domain (example.org): extensions with wire names are off"
        ),
        "{lines:?}"
    );
}

/// §4: an invalid domain, or one without `extended`, is a config error.
#[test]
fn an_invalid_or_unextended_domain_is_an_extension_error() {
    let mut config = Config::default();
    config.server = "127.0.0.1:1".into();
    config.extended = true;
    config.extension_domain = "me@jlcodesource.github.io".into();
    match Client::new(config.clone()) {
        Err(Error::Extension(m)) => assert!(m.contains("invalid extension domain"), "{m}"),
        other => panic!("{other:?}"),
    }
    config.extended = false;
    config.extension_domain = DOMAIN.into();
    match Client::new(config) {
        Err(Error::Extension(m)) => assert_eq!(m, "extension_domain requires extended"),
        other => panic!("{other:?}"),
    }
}
