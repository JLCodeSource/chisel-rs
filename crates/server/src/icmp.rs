//! The VPN's ICMP egress (decision 0007 §4): echo requests that passed policy on a packet
//! channel are sent from unprivileged ICMP sockets, and the replies go back to the client
//! as IP packets with its own identifier and address restored.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::time::{Duration, Instant};

use chisel_core::log::Logger;
use chisel_core::vpn::icmp::{self, Echo};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TrySendError;
use tokio::task::JoinHandle;

use crate::log::info;
use crate::vpn::{Egress, PacketPipe};

/// Packets waiting for the egress, and replies waiting for the packet channel.
const QUEUE: usize = 64;
/// The most pings in flight per packet channel: one socket each per client address,
/// destination and identifier.
const MAX_PINGS: usize = 64;
/// How long a ping's socket waits for further requests before it is closed.
const IDLE: Duration = Duration::from_secs(30);

/// The egress of a `--vpn` server, logging to `log`: each packet channel's echo requests
/// are sent from unprivileged ICMP sockets, and their replies come back to it. Where this
/// process may not open ICMP sockets (Windows; Linux without ping sockets for its group),
/// the reason is logged once, and the egress takes no packets, so each session says so
/// once and drops them.
pub fn egress(log: Logger) -> Egress {
    let said = Arc::new(AtomicBool::new(false));
    Arc::new(move |_| {
        let (to_egress, packets) = mpsc::channel(QUEUE);
        let (replies, from_egress) = mpsc::channel(QUEUE);
        match chisel_tunnel::icmp::available() {
            Ok(()) => {
                tokio::spawn(relay(packets, replies));
            }
            Err(e) => {
                if !said.swap(true, Ordering::Relaxed) {
                    info!(log, "vpn: ICMP echo is unsupported on this server: {e}");
                }
            }
        }
        PacketPipe {
            to_egress,
            from_egress,
        }
    })
}

/// The identifier the next ping socket sends with.
static NEXT_ID: AtomicU16 = AtomicU16::new(1);

/// One ping's socket, and the task that relays its replies.
struct Ping {
    socket: Arc<UdpSocket>,
    /// The identifier its requests carry. Linux replaces it with the socket's own, and
    /// gives the socket only its replies; elsewhere (macOS) it is kept, and replies are
    /// matched by it, since another socket to the same host may receive them too.
    id: u16,
    replies: JoinHandle<()>,
    last: Instant,
}

impl Drop for Ping {
    fn drop(&mut self) {
        self.replies.abort();
    }
}

/// Send each echo request in `packets` from the socket of its client address, destination
/// and identifier, opened at its first request; other packets are dropped (0007 §4).
async fn relay(mut packets: mpsc::Receiver<Vec<u8>>, replies: mpsc::Sender<Vec<u8>>) {
    let mut pings: HashMap<(IpAddr, IpAddr, u16), Ping> = HashMap::new();
    while let Some(packet) = packets.recv().await {
        let Some(echo) = icmp::echo_request(&packet) else {
            continue;
        };
        pings.retain(|_, p| p.last.elapsed() < IDLE && !p.replies.is_finished());
        let key = (echo.src, echo.dst, echo.id);
        if !pings.contains_key(&key) {
            if pings.len() >= MAX_PINGS {
                continue;
            }
            let Ok(socket) = chisel_tunnel::icmp::socket(echo.dst).await else {
                continue;
            };
            let socket = Arc::new(socket);
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let task = tokio::spawn(relay_replies(
                socket.clone(),
                echo.clone(),
                id,
                replies.clone(),
            ));
            pings.insert(
                key,
                Ping {
                    socket,
                    id,
                    replies: task,
                    last: Instant::now(),
                },
            );
        }
        let ping = pings.get_mut(&key).expect("opened above");
        ping.last = Instant::now();
        let request = Echo {
            id: ping.id,
            ..echo
        };
        let _ = ping.socket.send(&icmp::request_message(&request)).await;
    }
}

/// Relay the replies `socket` receives for `request`'s pings, sent with identifier `id`,
/// to the client, as IP packets from the host it pinged with the client's own identifier,
/// until the channel goes. A full queue drops a reply (0007 §5).
async fn relay_replies(
    socket: Arc<UdpSocket>,
    request: Echo,
    id: u16,
    replies: mpsc::Sender<Vec<u8>>,
) {
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = match socket.recv(&mut buf).await {
            Ok(n) => n,
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::ConnectionRefused | ErrorKind::ConnectionReset
                ) =>
            {
                continue;
            }
            Err(_) => return,
        };
        let Some((reply_id, seq, data)) = icmp::echo_reply(&buf[..n], request.dst.is_ipv6()) else {
            continue;
        };
        if !cfg!(target_os = "linux") && reply_id != id {
            continue;
        }
        let reply = icmp::reply_packet(&Echo {
            src: request.dst,
            dst: request.src,
            id: request.id,
            seq,
            data: data.to_vec(),
        });
        if let Err(TrySendError::Closed(_)) = replies.try_send(reply) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identities::Principal;
    use crate::session::tests::captured;
    use crate::vpn::PacketPipe;
    use chisel_core::vpn::icmp::{reply_packet, request_packet};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use std::time::Duration;

    /// Whether this platform gives this process unprivileged ICMP sockets: not on Windows,
    /// always on macOS, and on Linux when its group is in `net.ipv4.ping_group_range`. Read
    /// from the system, not from the code under test.
    fn ping_sockets_expected() -> bool {
        if cfg!(windows) {
            return false;
        }
        if !cfg!(target_os = "linux") {
            return true;
        }
        let range = std::fs::read_to_string("/proc/sys/net/ipv4/ping_group_range").unwrap();
        let bounds: Vec<u64> = range
            .split_whitespace()
            .map(|n| n.parse().unwrap())
            .collect();
        let gid = std::process::Command::new("id").arg("-g").output().unwrap();
        let gid: u64 = String::from_utf8(gid.stdout)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        (bounds[0]..=bounds[1]).contains(&gid)
    }

    fn principal() -> Principal {
        Principal {
            name: "alice".into(),
            fingerprint: "SHA256:test".into(),
        }
    }

    /// An echo request packet from the client's `src` to `dst`.
    fn ping(src: IpAddr, dst: IpAddr, id: u16, seq: u16, data: &[u8]) -> Vec<u8> {
        request_packet(&Echo {
            src,
            dst,
            id,
            seq,
            data: data.to_vec(),
        })
    }

    /// Ping `host` from the client address `client` through a fresh egress: where ICMP
    /// sockets exist, the reply comes back to the client with its identifier; elsewhere
    /// (Windows, Linux without ping sockets for this group) the egress says once why it
    /// takes no packets, and takes none (0007 §4).
    async fn ping_through_the_egress(client: IpAddr, host: IpAddr) {
        let (log, lines) = captured();
        let PacketPipe {
            to_egress,
            mut from_egress,
        } = egress(log)(&principal());
        let request = ping(client, host, 0x1234, 7, b"hello");
        if ping_sockets_expected() {
            to_egress.send(request).await.unwrap();
            let reply = tokio::time::timeout(Duration::from_secs(5), from_egress.recv())
                .await
                .expect("a reply within 5s")
                .expect("the egress is open");
            let want = Echo {
                src: host,
                dst: client,
                id: 0x1234,
                seq: 7,
                data: b"hello".to_vec(),
            };
            assert_eq!(reply, reply_packet(&want));
        } else {
            assert!(to_egress.send(request).await.is_err(), "the egress took it");
            let lines = lines.lock().unwrap().clone();
            assert!(
                lines
                    .iter()
                    .any(|l| l.contains("vpn: ICMP echo is unsupported on this server: ")),
                "{lines:#?}"
            );
        }
    }

    #[tokio::test]
    async fn an_ipv4_ping_is_answered_or_refused_as_documented() {
        let client = IpAddr::V4(Ipv4Addr::new(100, 64, 0, 7));
        ping_through_the_egress(client, Ipv4Addr::LOCALHOST.into()).await;
    }

    #[tokio::test]
    async fn an_ipv6_ping_is_answered_or_refused_as_documented() {
        let client = IpAddr::V6(Ipv6Addr::new(0xfd7a, 0, 0, 0, 0, 0, 0, 7));
        ping_through_the_egress(client, Ipv6Addr::LOCALHOST.into()).await;
    }

    /// crs-wwxa.9: a packet channel holds at most `MAX_PINGS` pings in flight; a request for
    /// one more distinct identifier gets no socket and no reply.
    #[tokio::test]
    async fn a_packet_channel_holds_at_most_max_pings() {
        if !ping_sockets_expected() {
            return;
        }
        let PacketPipe {
            to_egress,
            mut from_egress,
        } = egress(crate::log::stderr())(&principal());
        let (client, host) = (
            IpAddr::V4(Ipv4Addr::new(100, 64, 0, 7)),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
        );
        let ids = (1..=u16::try_from(MAX_PINGS + 1).unwrap()).collect::<Vec<_>>();
        for id in &ids {
            to_egress
                .send(ping(client, host, *id, 1, b"x"))
                .await
                .unwrap();
        }
        let mut answered = std::collections::HashSet::new();
        while let Ok(Some(reply)) =
            tokio::time::timeout(Duration::from_secs(2), from_egress.recv()).await
        {
            let want = |id| {
                reply_packet(&Echo {
                    src: host,
                    dst: client,
                    id,
                    seq: 1,
                    data: b"x".to_vec(),
                })
            };
            answered.extend(ids.iter().copied().filter(|id| want(*id) == reply));
        }
        assert!(answered.len() <= MAX_PINGS, "{} answered", answered.len());
        assert!(
            !answered.contains(ids.last().unwrap()),
            "the last was served"
        );
        assert!(!answered.is_empty(), "none were served");
    }

    /// Two clients pinging the same host with the same identifier each get their own reply;
    /// without ICMP sockets, neither ping is taken.
    #[tokio::test]
    async fn replies_go_to_the_client_that_asked() {
        let PacketPipe {
            to_egress,
            mut from_egress,
        } = egress(crate::log::stderr())(&principal());
        let host = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let (a, b) = (
            IpAddr::V4(Ipv4Addr::new(100, 64, 0, 7)),
            IpAddr::V4(Ipv4Addr::new(100, 64, 0, 8)),
        );
        if !ping_sockets_expected() {
            assert!(to_egress.send(ping(a, host, 9, 1, b"a")).await.is_err());
            return;
        }
        to_egress.send(ping(a, host, 9, 1, b"a")).await.unwrap();
        to_egress.send(ping(b, host, 9, 1, b"b")).await.unwrap();
        let mut got = Vec::new();
        for _ in 0..2 {
            got.push(
                tokio::time::timeout(Duration::from_secs(5), from_egress.recv())
                    .await
                    .unwrap()
                    .unwrap(),
            );
        }
        got.sort();
        let mut want: Vec<Vec<u8>> = [(a, b"a"), (b, b"b")]
            .iter()
            .map(|(dst, data)| {
                reply_packet(&Echo {
                    src: host,
                    dst: *dst,
                    id: 9,
                    seq: 1,
                    data: data.to_vec(),
                })
            })
            .collect();
        want.sort();
        assert_eq!(got, want);
    }
}
