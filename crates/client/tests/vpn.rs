//! Decision 0007 §2.1, §2.2, §2.4, §4, both sides: a chisel-rs client's VPN against an embedded
//! chisel-rs server, in process. Keys and passwords are made up at run time.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chisel_client::vpn::{DeviceEnd, VpnConfig, VpnError, VpnSetup, packet_device};
use chisel_client::{Client, Config, Error};
use chisel_core::log::LogSink;
use chisel_test_keys as test_keys;
use chisel_test_keys::TempFile;
use tokio::time::timeout;

#[path = "common/relay.rs"]
mod relay;
use relay::Relay;

const LONG: Duration = Duration::from_secs(10);
const DOMAIN: &str = "jlcodesource.github.io";

/// Log lines, collected.
type Lines = Arc<Mutex<Vec<String>>>;

fn sink() -> (LogSink, Lines) {
    let lines = Lines::default();
    let to = lines.clone();
    (
        LogSink::new(move |r| to.lock().unwrap().push(r.line())),
        lines,
    )
}

/// Waits until a line containing `want` has been logged.
async fn logged(lines: &Lines, want: &str) {
    let found = timeout(LONG, async {
        loop {
            if lines.lock().unwrap().iter().any(|l| l.contains(want)) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        found.is_ok(),
        "no line with {want:?} in {:#?}",
        lines.lock().unwrap()
    );
}

/// An extended server binding `key` to `alice`, with `vpn` (`null`: no entry), and VPN mode
/// as `vpn_mode` says; its verbose log lines, and the identities file.
async fn server(
    key: &test_keys::PrivateKey,
    vpn: serde_json::Value,
    vpn_mode: bool,
) -> (chisel_server::Server, Lines, TempFile) {
    configured_server(key, vpn, |config| config.vpn = vpn_mode).await
}

/// [`server`], with `configure` applied to its config last.
async fn configured_server(
    key: &test_keys::PrivateKey,
    vpn: serde_json::Value,
    configure: impl FnOnce(&mut chisel_server::Config),
) -> (chisel_server::Server, Lines, TempFile) {
    let line = key.public_key().to_openssh().unwrap();
    let mut alice = serde_json::json!({"keys": [line], "remotes": ["*"]});
    if !vpn.is_null() {
        alice["vpn"] = vpn;
    }
    let file = TempFile::new(
        "identities.json",
        &serde_json::json!({ "alice": alice }).to_string(),
    );
    let (log, lines) = sink();
    let mut config = chisel_server::Config::default();
    config.key_seed = "client-vpn-test".into();
    config.extended = true;
    config.extension_domain = DOMAIN.into();
    config.identities = file.path().to_owned();
    config.verbose = true;
    config.log = Some(log);
    configure(&mut config);
    let server = chisel_server::Server::new(config).unwrap();
    server.start("127.0.0.1", "0").await.unwrap();
    (server, lines, file)
}

/// A started extended client of `server` authenticating with `key`, with a VPN asking for
/// `routes`; the device's other end and the client's log lines.
async fn client(
    server: &chisel_server::Server,
    key: &test_keys::PrivateKey,
    routes: &[&str],
) -> (Client, DeviceEnd, Lines) {
    let (device, end) = packet_device(16);
    let mut vpn = VpnConfig::new(device);
    vpn.routes = routes.iter().map(|r| r.parse().unwrap()).collect();
    let (log, lines) = sink();
    let mut config = Config::default();
    config.server = format!("http://{}", server.local_addr().unwrap());
    config.fingerprint = server.fingerprint().into();
    config.extended = true;
    config.identity = test_keys::openssh(key);
    config.vpn = Some(vpn);
    config.max_retry_count = Some(0);
    config.log = Some(log);
    let client = Client::new(config).unwrap();
    client.start().await.unwrap();
    assert!(timeout(LONG, client.ready()).await.expect("connects"));
    (client, end, lines)
}

/// The VPN's outcome on the current connection, once it is known.
async fn vpn_outcome(client: &Client) -> Result<VpnSetup, VpnError> {
    timeout(LONG, async {
        loop {
            if let Some(outcome) = client.vpn() {
                return outcome;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the VPN is set up or refused")
}

/// §2.1: the client asks for its routes and gets them narrowed to the identity's policy.
#[tokio::test]
async fn the_client_is_granted_routes_within_policy() {
    let key = test_keys::ed25519();
    let (server, _, _file) = server(&key, serde_json::json!({"allow": ["10.0.0.0/8"]}), true).await;
    let (client, _end, lines) = client(&server, &key, &["10.1.0.0/16", "192.168.0.0/16"]).await;
    let setup = vpn_outcome(&client).await.expect("granted");
    let routes: Vec<String> = setup.routes.iter().map(|r| r.to_string()).collect();
    assert_eq!(routes, ["10.1.0.0/16"]);
    assert_eq!(setup.mtu, 1400);
    logged(&lines, "client: VPN: routes 10.1.0.0/16 (mtu 1400)").await;
    client.close();
}

/// §3: the client gets its identity's addresses from the server's pool, and the resolvers
/// its policy reaches, and logs them.
#[tokio::test]
async fn the_client_gets_its_addresses_and_resolvers() {
    let key = test_keys::ed25519();
    let vpn = serde_json::json!({"allow": ["10.0.0.0/8"], "address4": "100.99.0.7"});
    let (server, _, _file) = configured_server(&key, vpn, |config| {
        config.vpn = true;
        config.vpn_pool = vec!["100.99.0.0/16".into(), "fd00:99::/48".into()];
        config.vpn_dns = vec!["10.0.0.53".into(), "8.8.8.8".into()];
    })
    .await;
    let (client, _end, lines) = client(&server, &key, &[]).await;
    let setup = vpn_outcome(&client).await.expect("granted");
    assert_eq!(setup.address4, Some(std::net::Ipv4Addr::new(100, 99, 0, 7)));
    let address6 = setup.address6.expect("an IPv6 address");
    let pool: chisel_client::vpn::Route = "fd00:99::/48".parse().unwrap();
    assert!(pool.contains(address6.into()), "{address6}");
    assert_eq!(
        setup.dns,
        ["10.0.0.53".parse::<std::net::IpAddr>().unwrap()]
    );
    logged(
        &lines,
        &format!("client: VPN: addresses 100.99.0.7, {address6}"),
    )
    .await;
    logged(&lines, "client: VPN: resolvers 10.0.0.53").await;
    client.close();
}

/// An IPv4 echo request from `src` to `dst` (0007 §4); the kernel fills the checksum in.
fn echo_request(src: std::net::Ipv4Addr, dst: std::net::Ipv4Addr, data: &[u8]) -> Vec<u8> {
    let mut p = vec![0u8; 28];
    p[0] = 0x45;
    p[2..4].copy_from_slice(&u16::try_from(28 + data.len()).unwrap().to_be_bytes());
    p[8] = 64;
    p[9] = 1;
    p[12..16].copy_from_slice(&src.octets());
    p[16..20].copy_from_slice(&dst.octets());
    p[20] = 8;
    p[24..26].copy_from_slice(&0x0bee_u16.to_be_bytes());
    p[26..28].copy_from_slice(&3_u16.to_be_bytes());
    p.extend_from_slice(data);
    p
}

/// §2.2, §4: a ping from the device to a host the policy names crosses the packet channel,
/// and the server answers it from an unprivileged ICMP socket: the reply reaches the device
/// from that host, to the client's address, with its identifier. A server without ICMP
/// sockets (Windows, Linux without ping sockets for its group) says so instead.
#[tokio::test]
async fn a_ping_through_the_vpn_is_answered() {
    let key = test_keys::ed25519();
    let (server, server_lines, _file) =
        server(&key, serde_json::json!({"allow": ["127.0.0.1/32"]}), true).await;
    let (client, mut end, _) = client(&server, &key, &[]).await;
    let setup = vpn_outcome(&client).await.expect("granted");
    let me = setup.address4.expect("an IPv4 address");
    let host = std::net::Ipv4Addr::LOCALHOST;
    end.to_tunnel
        .send(echo_request(me, host, b"through the vpn"))
        .await
        .unwrap();
    let unsupported = "vpn: ICMP echo is unsupported on this server: ";
    let outcome = timeout(LONG, async {
        loop {
            tokio::select! {
                reply = end.from_tunnel.recv() => return reply.map(Ok),
                _ = tokio::time::sleep(Duration::from_millis(20)) => {
                    if server_lines.lock().unwrap().iter().any(|l| l.contains(unsupported)) {
                        return Some(Err(()));
                    }
                }
            }
        }
    })
    .await
    .expect("a reply, or the server's refusal")
    .expect("the device is open");
    match outcome {
        Ok(reply) => assert_eq!(
            reply,
            chisel_core::vpn::icmp::reply_packet(&chisel_core::vpn::icmp::Echo {
                src: host.into(),
                dst: me.into(),
                id: 0x0bee,
                seq: 3,
                data: b"through the vpn".to_vec(),
            })
        ),
        Err(()) => {
            if cfg!(target_os = "macos") {
                panic!("macOS has ICMP sockets, yet the server refused ICMP echo");
            }
            logged(&server_lines, "vpn: no egress takes packets; dropping them").await;
        }
    }
    client.close();
}

/// §2.1: an identity without a `vpn` entry is refused; plain remotes keep running (0005 §3).
#[tokio::test]
async fn a_refused_setup_is_the_clients_vpn_error() {
    let key = test_keys::ed25519();
    let (server, _, _file) = server(&key, serde_json::Value::Null, true).await;
    let (client, _end, lines) = client(&server, &key, &[]).await;
    assert_eq!(
        vpn_outcome(&client).await,
        Err(VpnError::Refused("vpn not allowed for this user".into()))
    );
    logged(
        &lines,
        "client: VPN: vpn-setup refused: vpn not allowed for this user",
    )
    .await;
    assert!(client.ready().await, "the connection stays up");
    client.close();
}

/// §2.4: a server without `--vpn` does not agree `vpn`: the VPN fails with the named error,
/// and the connection stays up.
#[tokio::test]
async fn a_server_without_vpn_mode_is_the_named_error() {
    let key = test_keys::ed25519();
    let (server, _, _file) =
        server(&key, serde_json::json!({"allow": ["10.0.0.0/8"]}), false).await;
    let (client, _end, lines) = client(&server, &key, &[]).await;
    assert_eq!(vpn_outcome(&client).await, Err(VpnError::NotNegotiated));
    logged(&lines, &format!("client: VPN: {}", VpnError::NotNegotiated)).await;
    assert!(client.ready().await, "the connection stays up");
    client.close();
}

/// 0007 §9: a VPN is an extension setting.
#[test]
fn a_vpn_without_extended_is_an_extension_error() {
    let (device, _end) = packet_device(1);
    let mut config = Config::default();
    config.server = "127.0.0.1:1".into();
    config.vpn = Some(VpnConfig::new(device));
    let err = Client::new(config).unwrap_err();
    assert!(matches!(err, Error::Extension(_)), "{err:?}");
    assert_eq!(err.to_string(), "vpn requires extended");
}

/// 0007 §8, §9: an adapter learns each connection's setup from `vpn_updates`, the first at
/// once and another after every reconnect, so it can re-apply addresses and routes.
#[tokio::test]
async fn vpn_updates_deliver_a_setup_on_each_connection() {
    let key = test_keys::ed25519();
    let (server, _, _file) = server(&key, serde_json::json!({"allow": ["10.0.0.0/8"]}), true).await;
    let relay = Relay::start("127.0.0.1:0", server.local_addr().unwrap()).await;
    let (device, _end) = packet_device(16);
    let mut config = Config::default();
    config.server = format!("http://{}", relay.addr);
    config.fingerprint = server.fingerprint().into();
    config.extended = true;
    config.identity = test_keys::openssh(&key);
    config.vpn = Some(VpnConfig::new(device));
    config.min_retry_interval = Duration::from_millis(50);
    let client = Client::new(config).unwrap();
    let mut updates = client
        .vpn_updates()
        .expect("a client with a VPN has updates");
    client.start().await.unwrap();
    let first = timeout(LONG, updates.next())
        .await
        .expect("the first setup");
    let routes: Vec<String> = first
        .unwrap()
        .unwrap()
        .routes
        .iter()
        .map(|r| r.to_string())
        .collect();
    assert_eq!(routes, ["10.0.0.0/8"]);
    relay.cut();
    let again = timeout(LONG, updates.next())
        .await
        .expect("a setup after the reconnect");
    assert!(again.unwrap().is_ok());
    client.close();
}

/// Without a VPN there is nothing to update.
#[test]
fn a_client_without_a_vpn_has_no_vpn_updates() {
    let mut config = Config::default();
    config.server = "127.0.0.1:1".into();
    let client = Client::new(config).unwrap();
    assert!(client.vpn_updates().is_none());
    assert!(client.vpn().is_none());
}
