//! Decision 0007 §2.1, §2.2, §2.4, §4, both sides: a chisel-rs client's VPN against an embedded
//! chisel-rs server, in process. Keys and passwords are made up at run time.

use std::io::ErrorKind;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chisel_client::vpn::{DeviceEnd, VpnConfig, VpnError, VpnSetup, packet_device};
use chisel_client::{Client, Config, Error};
use chisel_core::log::LogSink;
use chisel_core::vpn::icmp::{Echo, reply_packet, request_packet};
use chisel_test_keys as test_keys;
use chisel_test_keys::TempFile;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

#[allow(dead_code)]
mod common;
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
    let (log, lines) = sink();
    let client = started(server, key, VpnConfig::new(device), routes, log).await;
    (client, end, lines)
}

/// The config of an extended client of the server at `addr` (with `fingerprint`),
/// authenticating with `key`, with `vpn`.
fn vpn_client_config(
    addr: impl std::fmt::Display,
    fingerprint: &str,
    key: &test_keys::PrivateKey,
    vpn: VpnConfig,
) -> Config {
    let mut config = Config::default();
    config.server = format!("http://{addr}");
    config.fingerprint = fingerprint.into();
    config.extended = true;
    config.identity = test_keys::openssh(key);
    config.vpn = Some(vpn);
    config
}

/// A client of `server` with `vpn` asking for `routes`, logging to `log`, started and
/// connected, which gives up when the connection ends.
async fn started(
    server: &chisel_server::Server,
    key: &test_keys::PrivateKey,
    mut vpn: VpnConfig,
    routes: &[&str],
    log: LogSink,
) -> Client {
    vpn.routes = routes.iter().map(|r| r.parse().unwrap()).collect();
    let addr = server.local_addr().unwrap();
    let mut config = vpn_client_config(addr, server.fingerprint(), key, vpn);
    config.max_retry_count = Some(0);
    config.log = Some(log);
    let client = Client::new(config).unwrap();
    client.start().await.unwrap();
    assert!(timeout(LONG, client.ready()).await.expect("connects"));
    client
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
    let request = Echo {
        src: me.into(),
        dst: host.into(),
        id: 0x0bee,
        seq: 3,
        data: b"through the vpn".to_vec(),
    };
    end.to_tunnel.send(request_packet(&request)).await.unwrap();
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
            reply_packet(&Echo {
                src: request.dst,
                dst: request.src,
                ..request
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
    let vpn = VpnConfig::new(device);
    let mut config = vpn_client_config(relay.addr, server.fingerprint(), &key, vpn);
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

/// A started extended client of `server` authenticating with `key`, with a VPN in userspace
/// mode (no device) asking for `routes`, and a SOCKS5 proxy into it on `socks` if given.
async fn userspace_client(
    server: &chisel_server::Server,
    key: &test_keys::PrivateKey,
    routes: &[&str],
    socks: Option<SocketAddr>,
) -> Client {
    let mut vpn = VpnConfig::default();
    vpn.socks = socks;
    let client = started(server, key, vpn, routes, sink().0).await;
    vpn_outcome(&client).await.expect("the VPN is set up");
    client
}

/// A server whose identity may reach loopback, and its echo server's address.
async fn loopback_server(
    key: &test_keys::PrivateKey,
) -> (chisel_server::Server, Lines, TempFile, SocketAddr) {
    let (server, lines, file) =
        server(key, serde_json::json!({"allow": ["127.0.0.0/8"]}), true).await;
    let echo = SocketAddr::from(([127, 0, 0, 1], common::echo().await));
    (server, lines, file, echo)
}

/// Bytes written to `conn` come back.
async fn echoes<S: AsyncReadExt + AsyncWriteExt + Unpin>(conn: &mut S) {
    conn.write_all(b"through the vpn").await.unwrap();
    let mut got = [0u8; 15];
    timeout(LONG, conn.read_exact(&mut got))
        .await
        .expect("the echo comes back")
        .unwrap();
    assert_eq!(&got, b"through the vpn");
}

/// 0007 §1, §2.3, crs-10g.3: in userspace mode `vpn_connect` opens a `vpn-tcp@D` flow, and
/// the server connects to the destination on its own network.
#[tokio::test]
async fn vpn_connect_reaches_a_tcp_server_behind_the_server() {
    let key = test_keys::ed25519();
    let (server, _, _file, echo) = loopback_server(&key).await;
    let client = userspace_client(&server, &key, &[], None).await;
    let mut conn = client.vpn_connect(echo).await.expect("a flow");
    echoes(&mut conn).await;
    client.close();
}

/// 0007 §5: a closed port behind the VPN is refused, as on a real network.
#[tokio::test]
async fn vpn_connect_to_a_closed_port_is_refused() {
    let key = test_keys::ed25519();
    let (server, _, _file, _) = loopback_server(&key).await;
    let client = userspace_client(&server, &key, &[], None).await;
    let closed = SocketAddr::from(([127, 0, 0, 1], common::free_port()));
    let err = client.vpn_connect(closed).await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::ConnectionRefused, "{err}");
    client.close();
}

/// 0007 §3: the client opens flows only to its granted routes; nothing reaches the server.
#[tokio::test]
async fn vpn_connect_outside_the_routes_is_unreachable() {
    let key = test_keys::ed25519();
    let (server, server_lines, _file, _) = loopback_server(&key).await;
    let client = userspace_client(&server, &key, &[], None).await;
    let err = client
        .vpn_connect("10.1.2.3:80".parse().unwrap())
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NetworkUnreachable, "{err}");
    assert_eq!(err.to_string(), "no VPN route to 10.1.2.3:80");
    assert!(
        !server_lines
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("tcp flow")),
        "no flow was opened"
    );
    client.close();
}

/// Without a VPN on the connection there is nothing to connect through.
#[tokio::test]
async fn vpn_connect_without_a_vpn_is_not_connected() {
    let key = test_keys::ed25519();
    let (server, _, _file) =
        server(&key, serde_json::json!({"allow": ["127.0.0.0/8"]}), false).await;
    let (client, _end, _) = client(&server, &key, &[]).await;
    assert_eq!(vpn_outcome(&client).await, Err(VpnError::NotNegotiated));
    let err = client
        .vpn_connect("127.0.0.1:80".parse().unwrap())
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotConnected, "{err}");
    assert_eq!(
        err.to_string(),
        format!("no VPN: {}", VpnError::NotNegotiated)
    );
    client.close();
}

/// A SOCKS5 `CONNECT` to `dst` on the proxy at `socks`: the connection and the reply code.
async fn socks_connect(socks: SocketAddr, dst: &[u8]) -> (TcpStream, u8) {
    let mut conn = timeout(LONG, async {
        loop {
            if let Ok(c) = TcpStream::connect(socks).await {
                return c;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the proxy listens");
    conn.write_all(&[5, 1, 0]).await.unwrap();
    let mut method = [0u8; 2];
    conn.read_exact(&mut method).await.unwrap();
    assert_eq!(method, [5, 0], "no authentication");
    let mut request = vec![5, 1, 0];
    request.extend_from_slice(dst);
    conn.write_all(&request).await.unwrap();
    let mut head = [0u8; 4];
    timeout(LONG, conn.read_exact(&mut head))
        .await
        .expect("a reply")
        .unwrap();
    let rest = match head[3] {
        1 => 4 + 2,
        4 => 16 + 2,
        other => panic!("reply address type {other}"),
    };
    let mut bound = vec![0u8; rest];
    conn.read_exact(&mut bound).await.unwrap();
    (conn, head[1])
}

/// SOCKS5's IPv4 address form of `addr`.
fn socks_v4(addr: SocketAddr) -> Vec<u8> {
    let SocketAddr::V4(a) = addr else {
        panic!("IPv4 only")
    };
    let mut out = vec![1];
    out.extend_from_slice(&a.ip().octets());
    out.extend_from_slice(&a.port().to_be_bytes());
    out
}

/// crs-10g.3: userspace mode's SOCKS5 proxy carries a `CONNECT` through the VPN.
#[tokio::test]
async fn the_socks_proxy_connects_through_the_vpn() {
    let key = test_keys::ed25519();
    let (server, _, _file, echo) = loopback_server(&key).await;
    let socks = SocketAddr::from(([127, 0, 0, 1], common::free_port()));
    let client = userspace_client(&server, &key, &[], Some(socks)).await;
    let (mut conn, code) = socks_connect(socks, &socks_v4(echo)).await;
    assert_eq!(code, 0, "succeeded");
    echoes(&mut conn).await;
    client.close();
}

/// crs-10g.3: the proxy answers a failed flow with the SOCKS5 reply that names it: refused
/// (5) for a closed port, network unreachable (3) outside the routes, and host unreachable
/// (4) for a name that does not resolve.
#[tokio::test]
async fn the_socks_proxy_replies_with_why_a_flow_failed() {
    let key = test_keys::ed25519();
    let (server, _, _file, _) = loopback_server(&key).await;
    let socks = SocketAddr::from(([127, 0, 0, 1], common::free_port()));
    let client = userspace_client(&server, &key, &[], Some(socks)).await;
    let closed = SocketAddr::from(([127, 0, 0, 1], common::free_port()));
    assert_eq!(socks_connect(socks, &socks_v4(closed)).await.1, 5);
    let outside: SocketAddr = "10.1.2.3:80".parse().unwrap();
    assert_eq!(socks_connect(socks, &socks_v4(outside)).await.1, 3);
    assert_eq!(
        socks_connect(socks, &socks_name("no-such-host.invalid", 80))
            .await
            .1,
        4
    );
    client.close();
}

/// SOCKS5's name form of `host:port`.
fn socks_name(host: &str, port: u16) -> Vec<u8> {
    let mut out = vec![3, u8::try_from(host.len()).unwrap()];
    out.extend_from_slice(host.as_bytes());
    out.extend_from_slice(&port.to_be_bytes());
    out
}

/// 0007 §3: with no resolvers granted the client keeps the OS resolver, so a name reaches the
/// VPN at its address within the granted routes.
#[tokio::test]
async fn the_socks_proxy_resolves_names_with_the_os_when_no_resolver_is_granted() {
    let key = test_keys::ed25519();
    let (server, _, _file, echo) = loopback_server(&key).await;
    let socks = SocketAddr::from(([127, 0, 0, 1], common::free_port()));
    let client = userspace_client(&server, &key, &[], Some(socks)).await;
    let (mut conn, code) = socks_connect(socks, &socks_name("localhost", echo.port())).await;
    assert_eq!(code, 0, "succeeded");
    echoes(&mut conn).await;
    client.close();
}

/// A UDP echo server on loopback; its address.
async fn udp_echo() -> SocketAddr {
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let addr = socket.local_addr().unwrap();
    tokio::spawn(async move {
        let mut buf = [0u8; 2048];
        while let Ok((n, from)) = socket.recv_from(&mut buf).await {
            let _ = socket.send_to(&buf[..n], from).await;
        }
    });
    addr
}

/// crs-10g.3: a SOCKS5 `UDP ASSOCIATE` relays each datagram as a `vpn-udp@D` flow, and the
/// reply comes back with a header naming the responder.
#[tokio::test]
async fn the_socks_proxy_relays_udp_through_the_vpn() {
    let key = test_keys::ed25519();
    let (server, _, _file, _) = loopback_server(&key).await;
    let echo = udp_echo().await;
    let socks = SocketAddr::from(([127, 0, 0, 1], common::free_port()));
    let client = userspace_client(&server, &key, &[], Some(socks)).await;
    let mut control = timeout(LONG, async {
        loop {
            if let Ok(c) = TcpStream::connect(socks).await {
                return c;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the proxy listens");
    control.write_all(&[5, 1, 0]).await.unwrap();
    let mut method = [0u8; 2];
    control.read_exact(&mut method).await.unwrap();
    control
        .write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0])
        .await
        .unwrap();
    let mut reply = [0u8; 10];
    timeout(LONG, control.read_exact(&mut reply))
        .await
        .expect("a reply")
        .unwrap();
    assert_eq!(reply[..4], [5, 0, 0, 1], "associated over IPv4");
    let relay = SocketAddr::from((
        [reply[4], reply[5], reply[6], reply[7]],
        u16::from_be_bytes([reply[8], reply[9]]),
    ));
    let udp = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut datagram = vec![0, 0, 0];
    datagram.extend(socks_v4(echo));
    datagram.extend_from_slice(b"ping over the vpn");
    let mut buf = [0u8; 2048];
    // UDP may drop the first datagram while the flow opens; send until one comes back.
    let n = timeout(LONG, async {
        loop {
            udp.send_to(&datagram, relay).await.unwrap();
            let got = timeout(Duration::from_millis(500), udp.recv_from(&mut buf)).await;
            if let Ok(Ok((n, _))) = got {
                return n;
            }
        }
    })
    .await
    .expect("the echo comes back");
    assert_eq!(
        &buf[..n],
        &datagram[..],
        "the responder's header, then the payload"
    );
    client.close();
}

/// An HTTP proxy client's `CONNECT` to `target` at the proxy at `http`: the connection and
/// the status code.
async fn http_connect(http: SocketAddr, target: &str) -> (TcpStream, u16) {
    let mut conn = timeout(LONG, async {
        loop {
            if let Ok(c) = TcpStream::connect(http).await {
                return c;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the proxy listens");
    let request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n");
    conn.write_all(request.as_bytes()).await.unwrap();
    let mut head = Vec::new();
    timeout(LONG, async {
        while !head.ends_with(b"\r\n\r\n") {
            head.push(conn.read_u8().await.unwrap());
        }
    })
    .await
    .expect("a response");
    let line = String::from_utf8(head).unwrap();
    let code = line.split(' ').nth(1).unwrap().parse().unwrap();
    (conn, code)
}

/// A started userspace client of `server` whose VPN has an HTTP proxy at `http`.
async fn http_proxy_client(
    server: &chisel_server::Server,
    key: &test_keys::PrivateKey,
    http: SocketAddr,
) -> Client {
    let mut vpn = VpnConfig::default();
    vpn.http = Some(http);
    let client = started(server, key, vpn, &[], sink().0).await;
    vpn_outcome(&client).await.expect("the VPN is set up");
    client
}

/// crs-10g.3: userspace mode's HTTP proxy carries a `CONNECT` through the VPN.
#[tokio::test]
async fn the_http_proxy_connects_through_the_vpn() {
    let key = test_keys::ed25519();
    let (server, _, _file, echo) = loopback_server(&key).await;
    let http = SocketAddr::from(([127, 0, 0, 1], common::free_port()));
    let client = http_proxy_client(&server, &key, http).await;
    let (mut conn, code) = http_connect(http, &echo.to_string()).await;
    assert_eq!(code, 200);
    echoes(&mut conn).await;
    let (mut conn, code) = http_connect(http, &format!("localhost:{}", echo.port())).await;
    assert_eq!(code, 200, "a name, resolved");
    echoes(&mut conn).await;
    client.close();
}

/// crs-10g.3: a failed `CONNECT` is answered with the status that names it: 502 for a closed
/// port or a name that does not resolve, 403 outside the routes.
#[tokio::test]
async fn the_http_proxy_answers_a_failed_connect_with_its_status() {
    let key = test_keys::ed25519();
    let (server, _, _file, _) = loopback_server(&key).await;
    let http = SocketAddr::from(([127, 0, 0, 1], common::free_port()));
    let client = http_proxy_client(&server, &key, http).await;
    let closed = SocketAddr::from(([127, 0, 0, 1], common::free_port()));
    assert_eq!(http_connect(http, &closed.to_string()).await.1, 502);
    assert_eq!(http_connect(http, "10.1.2.3:80").await.1, 403);
    assert_eq!(http_connect(http, "no-such-host.invalid:80").await.1, 502);
    client.close();
}
