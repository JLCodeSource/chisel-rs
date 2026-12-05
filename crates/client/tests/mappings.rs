//! Decision 0011 §8, §9: the client side of dynamic port mappings, against an embedded
//! extended server whose identities file gives the client's key a `mappings` policy.

use std::io::{Read, Write};
use std::time::Duration;

use chisel_client::{Client, Config, Error, Mapping, MappingError, MappingLimits, MappingState};
use chisel_test_keys::{self as test_keys, TempFile};
use tokio::time::timeout;

const LONG: Duration = Duration::from_secs(10);
const DOMAIN: &str = "jlcodesource.github.io";

/// Forward to and reverse binds on loopback, ports 1024 and up, at most 8 mappings.
fn policy() -> serde_json::Value {
    serde_json::json!({
        "max": 8,
        "forward": [{"to": "127.0.0.0/8", "ports": "1024-65535"}],
        "reverse": [{"bind": "127.0.0.1", "ports": "1024-65535"}]
    })
}

/// An identities file binding `key` to `alice`, with `mappings` (none: no permission).
fn identities(key: &test_keys::PrivateKey, mappings: Option<serde_json::Value>) -> TempFile {
    let mut alice = serde_json::json!({
        "keys": [key.public_key().to_openssh().unwrap()],
        "remotes": ["*"],
    });
    if let Some(m) = mappings {
        alice["mappings"] = m;
    }
    TempFile::new(
        "identities.json",
        &serde_json::json!({ "alice": alice }).to_string(),
    )
}

async fn server(file: &TempFile, port: &str) -> chisel_server::Server {
    let mut config = chisel_server::Config::default();
    config.key_seed = "client-mappings-test".into();
    config.extended = true;
    config.extension_domain = DOMAIN.into();
    config.identities = file.path().to_owned();
    let server = chisel_server::Server::new(config).unwrap();
    server.start("127.0.0.1", port).await.unwrap();
    server
}

fn client(server: &chisel_server::Server, key: &test_keys::PrivateKey) -> Client {
    let mut config = Config::default();
    config.server = format!("127.0.0.1:{}", server.local_addr().unwrap().port());
    config.extended = true;
    config.extension_domain = DOMAIN.into();
    config.identity = test_keys::openssh(key);
    config.min_retry_interval = Duration::from_millis(50);
    config.max_retry_interval = Duration::from_millis(200);
    Client::new(config).unwrap()
}

/// A connected client and its server, with `mappings` as alice's permission.
struct Setup {
    client: Client,
    server: chisel_server::Server,
    _file: TempFile,
}

async fn setup(mappings: Option<serde_json::Value>) -> Setup {
    let key = test_keys::ed25519();
    let file = identities(&key, mappings);
    let server = server(&file, "0").await;
    let client = client(&server, &key);
    client.start().await.unwrap();
    assert!(timeout(LONG, client.ready()).await.expect("connects"));
    Setup {
        client,
        server,
        _file: file,
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A TCP echo server on loopback; its address.
fn echo() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for mut conn in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut buf = [0u8; 1024];
                while let Ok(n) = conn.read(&mut buf) {
                    if n == 0 || conn.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            });
        }
    });
    addr
}

/// Connect to `addr` and check it echoes; the open connection.
fn round_trip(addr: &str) -> std::net::TcpStream {
    let mut conn = std::net::TcpStream::connect(addr).unwrap();
    conn.set_read_timeout(Some(LONG)).unwrap();
    conn.write_all(b"ping").unwrap();
    let mut buf = [0u8; 4];
    conn.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"ping");
    conn
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f).await.unwrap()
}

fn mapping_error(result: Result<impl std::fmt::Debug, Error>) -> MappingError {
    match result {
        Err(Error::Mapping(e)) => e,
        other => panic!("expected a mapping error, got {other:?}"),
    }
}

/// §8: with an identity whose policy allows mappings, `mappings` is agreed and its limits
/// are the server's answer.
#[tokio::test]
async fn mappings_are_negotiated_with_their_limits() {
    let s = setup(Some(policy())).await;
    let limits: MappingLimits = s.client.mappings_negotiated().expect("agreed");
    assert_eq!((limits.max, limits.rate.as_str()), (8, "10/s"));
    assert!(s.client.mappings().is_empty());
}

/// §8: without the permission nothing is agreed, and every operation says so.
#[tokio::test]
async fn without_the_permission_operations_are_not_negotiated() {
    let s = setup(None).await;
    assert_eq!(s.client.mappings_negotiated(), None);
    let add = s
        .client
        .add_mapping(Mapping::new(
            "web",
            format!("R:127.0.0.1:{}:x:1", free_port()),
        ))
        .await;
    assert!(
        matches!(mapping_error(add), MappingError::NotNegotiated(_)),
        "add"
    );
    let remove = s.client.remove_mapping("web", Duration::ZERO).await;
    assert!(
        matches!(mapping_error(remove), MappingError::NotNegotiated(_)),
        "remove"
    );
}

/// §8, §5: a reverse mapping is bound by the server and reaches the client's local target;
/// once `remove_mapping` returns, nothing listens on the bind and the live connection is
/// closed.
#[tokio::test]
async fn a_reverse_mapping_is_added_reached_listed_and_removed() {
    let s = setup(Some(policy())).await;
    let target = echo();
    let port = free_port();
    let remote = format!("R:127.0.0.1:{port}:{target}");
    let stats = s
        .client
        .add_mapping(Mapping::new("web", remote.clone()))
        .await
        .unwrap();
    let bound = format!("127.0.0.1:{port}");
    assert_eq!(stats.id.as_deref(), Some("web"));
    assert_eq!(stats.remote, remote);
    assert_eq!(stats.state, MappingState::Active);
    assert_eq!(stats.bound.as_deref(), Some(bound.as_str()));
    let conn = {
        let bound = bound.clone();
        blocking(move || round_trip(&bound)).await
    };
    let listed = s.client.mappings();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id.as_deref(), Some("web"));
    let closed = s
        .client
        .remove_mapping("web", Duration::ZERO)
        .await
        .unwrap();
    assert_eq!(closed, 1);
    assert!(
        std::net::TcpStream::connect(&bound).is_err(),
        "the bind is closed"
    );
    blocking(move || {
        let mut conn = conn;
        let mut buf = [0u8; 1];
        assert!(
            matches!(conn.read(&mut buf), Ok(0) | Err(_)),
            "the live connection is closed"
        );
    })
    .await;
    assert!(s.client.mappings().is_empty());
    drop(s.server);
}

/// §8: the server's refusals become `MappingError`s, and nothing is kept.
#[tokio::test]
async fn refusals_are_mapping_errors() {
    let s = setup(Some(policy())).await;
    let denied = s
        .client
        .add_mapping(Mapping::new(
            "web",
            format!("R:0.0.0.0:{}:x:1", free_port()),
        ))
        .await;
    match mapping_error(denied) {
        MappingError::Denied(text) => assert!(text.contains("not allowed"), "{text}"),
        other => panic!("{other:?}"),
    }
    let remote = format!("R:127.0.0.1:{}:x:1", free_port());
    s.client
        .add_mapping(Mapping::new("web", remote.clone()))
        .await
        .unwrap();
    let duplicate = s.client.add_mapping(Mapping::new("web", remote)).await;
    assert!(matches!(mapping_error(duplicate), MappingError::Duplicate));
    let invalid = s
        .client
        .add_mapping(Mapping::new(
            "a b",
            format!("R:127.0.0.1:{}:x:1", free_port()),
        ))
        .await;
    assert!(matches!(mapping_error(invalid), MappingError::Invalid(_)));
    let unsupported = s.client.add_mapping(Mapping::new("s", "socks")).await;
    assert!(matches!(
        mapping_error(unsupported),
        MappingError::Unsupported(_)
    ));
    let missing = s.client.remove_mapping("nope", Duration::ZERO).await;
    assert!(matches!(mapping_error(missing), MappingError::NotFound));
    assert_eq!(s.client.mappings().len(), 1, "only web");
}

/// The connection is closed: it reads EOF or an error.
async fn assert_closed(conn: std::net::TcpStream) {
    blocking(move || {
        let mut conn = conn;
        let mut buf = [0u8; 1];
        assert!(
            matches!(conn.read(&mut buf), Ok(0) | Err(_)),
            "the live connection is closed"
        );
    })
    .await;
}

/// §8, §5: a forward mapping listens locally and its connections reach the destination the
/// server dials; once `remove_mapping` returns, the local listener and its live connections
/// are closed.
#[tokio::test]
async fn a_forward_mapping_listens_locally_and_is_removed() {
    let s = setup(Some(policy())).await;
    let target = echo();
    let local = format!("127.0.0.1:{}", free_port());
    let remote = format!("{local}:{target}");
    let stats = s
        .client
        .add_mapping(Mapping::new("db", remote.clone()))
        .await
        .unwrap();
    assert_eq!(
        (stats.remote.as_str(), &stats.state, &stats.bound),
        (remote.as_str(), &MappingState::Active, &None)
    );
    let conn = {
        let local = local.clone();
        blocking(move || round_trip(&local)).await
    };
    let closed = s.client.remove_mapping("db", Duration::ZERO).await.unwrap();
    assert_eq!(closed, 1);
    assert!(
        std::net::TcpStream::connect(&local).is_err(),
        "the local listener is closed"
    );
    assert_closed(conn).await;
    assert!(s.client.mappings().is_empty());
}

/// A forward mapping whose local port is taken fails before asking the server, and
/// nothing is kept.
#[tokio::test]
async fn a_taken_local_port_is_bind_failed() {
    let s = setup(Some(policy())).await;
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let remote = format!("{}:{}", taken.local_addr().unwrap(), echo());
    let add = s.client.add_mapping(Mapping::new("db", remote)).await;
    assert!(matches!(mapping_error(add), MappingError::BindFailed(_)));
    assert!(s.client.mappings().is_empty());
    let local = format!("127.0.0.1:{}", free_port());
    s.client
        .add_mapping(Mapping::new("db", format!("{local}:{}", echo())))
        .await
        .expect("the id is free on the server too");
}

/// §4: `replace_mapping` moves a mapping atomically: the new one works, the old bind is
/// closed, and the list shows the new remote.
#[tokio::test]
async fn replace_moves_a_reverse_mapping() {
    let s = setup(Some(policy())).await;
    let target = echo();
    let (old, new) = (free_port(), free_port());
    let remote = |port: u16| format!("R:127.0.0.1:{port}:{target}");
    s.client
        .add_mapping(Mapping::new("web", remote(old)))
        .await
        .unwrap();
    let stats = s
        .client
        .replace_mapping(Mapping::new("web", remote(new)))
        .await
        .unwrap();
    let bound = format!("127.0.0.1:{new}");
    assert_eq!(stats.bound.as_deref(), Some(bound.as_str()));
    assert!(std::net::TcpStream::connect(("127.0.0.1", old)).is_err());
    blocking(move || round_trip(&bound)).await;
    let listed = s.client.mappings();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].remote, remote(new));
}

/// §4: a replacement the server refuses leaves the old mapping in place; replacing an
/// unknown id is `NotFound`.
#[tokio::test]
async fn a_refused_replace_keeps_the_old_mapping() {
    let s = setup(Some(policy())).await;
    let target = echo();
    let port = free_port();
    let remote = format!("R:127.0.0.1:{port}:{target}");
    s.client
        .add_mapping(Mapping::new("web", remote.clone()))
        .await
        .unwrap();
    let refused = s
        .client
        .replace_mapping(Mapping::new(
            "web",
            format!("R:0.0.0.0:{}:x:1", free_port()),
        ))
        .await;
    assert!(matches!(mapping_error(refused), MappingError::Denied(_)));
    assert_eq!(s.client.mappings()[0].remote, remote);
    blocking(move || round_trip(&format!("127.0.0.1:{port}"))).await;
    let unknown = s
        .client
        .replace_mapping(Mapping::new(
            "nope",
            format!("R:127.0.0.1:{}:x:1", free_port()),
        ))
        .await;
    assert!(matches!(mapping_error(unknown), MappingError::NotFound));
}

/// §4: replacing a forward mapping on the same local port keeps the listener (it could not
/// be bound twice); the old connections are closed and new ones work.
#[tokio::test]
async fn replace_on_the_same_local_port_keeps_the_listener() {
    let s = setup(Some(policy())).await;
    let local = format!("127.0.0.1:{}", free_port());
    s.client
        .add_mapping(Mapping::new("db", format!("{local}:{}", echo())))
        .await
        .unwrap();
    let conn = {
        let local = local.clone();
        blocking(move || round_trip(&local)).await
    };
    s.client
        .replace_mapping(Mapping::new("db", format!("{local}:{}", echo())))
        .await
        .unwrap();
    assert_closed(conn).await;
    blocking(move || round_trip(&local)).await;
}
