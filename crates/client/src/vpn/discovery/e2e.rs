//! Decision 0013 §16.8 step 3, both clients and a server: an offerer's relay sends an answer
//! to the hub, and a consumer that opted in has it put on its network. The multicast groups are
//! stood in for by loopback sockets.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chisel_core::discovery::samples;
use chisel_core::log::LogSink;
use chisel_test_keys as test_keys;
use chisel_test_keys::TempFile;
use tokio::net::UdpSocket;
use tokio::time::timeout;

use super::{Lan, Role, TEST_LAN, TestLan};
use crate::vpn::VpnConfig;
use crate::{Client, Config};

const DOMAIN: &str = "jlcodesource.github.io";

/// A loopback socket on a port of its own.
fn socket() -> UdpSocket {
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    UdpSocket::from_std(socket).unwrap()
}

/// What a test sees of the sockets a role was given.
#[derive(Default)]
struct Sockets {
    /// The owner's LAN listeners (mDNS, SSDP), where the LAN's hosts send.
    owner: Mutex<Option<(SocketAddr, SocketAddr)>>,
    /// The consumer's listeners, where its local hosts send queries.
    consumer: Mutex<Option<(SocketAddr, SocketAddr)>>,
}

/// A `Lan` of loopback sockets whose groups are `groups`, noting the listeners in `seen`.
fn lan(groups: (SocketAddr, SocketAddr), seen: &Mutex<Option<(SocketAddr, SocketAddr)>>) -> Lan {
    let lan = Lan {
        mdns: socket(),
        ssdp: socket(),
        mdns_send: socket(),
        ssdp_send: socket(),
        mdns_group: groups.0,
        ssdp_group: groups.1,
    };
    *seen.lock().unwrap() = Some((
        lan.mdns.local_addr().unwrap(),
        lan.ssdp.local_addr().unwrap(),
    ));
    lan
}

fn sink() -> LogSink {
    LogSink::new(|_| {})
}

async fn client(
    server: &chisel_server::Server,
    key: &test_keys::PrivateKey,
    vpn: VpnConfig,
) -> Client {
    let config = Config {
        server: format!("http://{}", server.local_addr().unwrap()),
        fingerprint: server.fingerprint().into(),
        extended: true,
        identity: test_keys::openssh(key),
        vpn: Some(vpn),
        max_retry_count: Some(0),
        log: Some(sink()),
        ..Config::default()
    };
    let client = Client::new(config).unwrap();
    client.start().await.unwrap();
    assert!(
        timeout(Duration::from_secs(10), client.ready())
            .await
            .expect("connects")
    );
    client
}

/// An allowed answer from the offerer's LAN arrives on the consumer's network; one for a
/// service type the offer did not ask for, and one that names a host outside the offer, do not.
// Linux only: the rest of 127.0.0.0/8 is not bound on macOS.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn an_answer_crosses_to_a_consumer_that_opted_in_and_the_rest_are_dropped() {
    let (lab_key, alice_key) = (test_keys::ed25519(), test_keys::ed25519());
    let line = |k: &test_keys::PrivateKey| k.public_key().to_openssh().unwrap();
    let file = TempFile::new(
        "identities.json",
        &serde_json::json!({
            "lab": {"keys": [line(&lab_key)], "remotes": ["*"],
                "vpn": {"offer": [{"to": "127.0.0.7/32", "discovery": ["mdns"]}]}},
            "alice": {"keys": [line(&alice_key)], "remotes": ["*"],
                "vpn": {"allow": ["10.0.0.0/8"],
                    "reach": [{"from": "lab", "to": "127.0.0.7/32", "discovery": true}]}},
        })
        .to_string(),
    );
    let mut config = chisel_server::Config::default();
    config.key_seed = "discovery-e2e".into();
    config.extended = true;
    config.extension_domain = DOMAIN.into();
    config.identities = file.path().to_owned();
    config.vpn = true;
    config.vpn_offer = true;
    let server = chisel_server::Server::new(config).unwrap();
    server.start("127.0.0.1", "0").await.unwrap();

    // The consumer's network: where its emitter sends, and what it would hear.
    let network = socket();
    let network_at = network.local_addr().unwrap();
    // The offerer's LAN: where its queries would go.
    let lan_group = socket();
    let sockets = Arc::new(Sockets::default());
    let seen = sockets.clone();
    let groups = (
        lan_group.local_addr().unwrap(),
        lan_group.local_addr().unwrap(),
    );
    let factory: TestLan = Arc::new(move |role| {
        Ok(match role {
            Role::Owner => lan(groups, &seen.owner),
            Role::Consumer => lan((network_at, network_at), &seen.consumer),
        })
    });
    *TEST_LAN.lock().unwrap() = Some(factory);

    let offering = VpnConfig {
        offers: vec!["127.0.0.7/32~mdns".parse().unwrap()],
        ..VpnConfig::default()
    };
    let _lab = client(&server, &lab_key, offering).await;
    let consuming = VpnConfig {
        discover: Some("127.0.0.1".parse().unwrap()),
        ..VpnConfig::default()
    };
    let _alice = client(&server, &alice_key, consuming).await;

    let hosts = timeout(Duration::from_secs(10), async {
        loop {
            if let Some(at) = *sockets.owner.lock().unwrap()
                && sockets.consumer.lock().unwrap().is_some()
            {
                return at;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("both ends start");
    // The LAN host is inside the offer, so it is a loopback address of its own.
    let lan_host = UdpSocket::bind("127.0.0.7:0").await.unwrap();
    let ip: std::net::IpAddr = "127.0.0.7".parse().unwrap();
    let outside: std::net::IpAddr = "10.1.1.1".parse().unwrap();
    for bad in [
        samples::mdns_answer("_smb._tcp.local", &[ip]),
        samples::mdns_answer("_ipp._tcp.local", &[outside]),
    ] {
        lan_host.send_to(&bad, hosts.0).await.unwrap();
    }
    let good = samples::mdns_answer("_ipp._tcp.local", &[ip]);
    // Sent until it arrives: the hub may not have both peers attached yet.
    let mut buf = [0u8; 2048];
    let got = timeout(Duration::from_secs(10), async {
        loop {
            lan_host.send_to(&good, hosts.0).await.unwrap();
            if let Ok(Ok((n, _))) =
                timeout(Duration::from_millis(300), network.recv_from(&mut buf)).await
            {
                return buf[..n].to_vec();
            }
        }
    })
    .await
    .expect("the allowed answer arrives");
    assert_eq!(got, good);

    // A query on the consumer's network goes back to the offerer's LAN; one for a service the
    // offer does not allow does not.
    let local = socket();
    let heard = sockets.consumer.lock().unwrap().unwrap().0;
    let query = samples::mdns_query("_ipp._tcp.local");
    local
        .send_to(&samples::mdns_query("_smb._tcp.local"), heard)
        .await
        .unwrap();
    local.send_to(&query, heard).await.unwrap();
    let n = timeout(Duration::from_secs(10), lan_group.recv_from(&mut buf))
        .await
        .expect("the query reaches the LAN")
        .unwrap()
        .0;
    assert_eq!(&buf[..n], &query[..]);
}
