//! The server's end of the L3 mode (decision 0019 §2, §4, §6): one packet device for every L3
//! session, and each session's lane. A packet from a lane passes the packet engine and the
//! identity's policy before the device has it; a packet from the device goes to the session
//! its destination belongs to, when it is a reply to a flow that session started. Routing
//! between the device and the network is the operator's.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use chisel_core::log::Logger;
use chisel_core::prefix::Prefix;
use chisel_tunnel::l3::{Engine, Limits, Protocols, Sources, send_or_answer};
use chisel_tunnel::quic_flows::{Lane, Sent};
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

use crate::PacketDevice;
use crate::log::info;
use crate::vpn::LivePolicy;

/// Packets waiting for one session's lane before the newest are dropped.
const SESSION_QUEUE: usize = 1024;

/// Where a session's granted L3 address waits for its lane.
pub(crate) type Granted = Arc<Mutex<Option<Ipv6Addr>>>;

/// The sessions with a lane, by their address.
type Peers = Arc<Mutex<HashMap<Ipv6Addr, Peer>>>;

/// A session's hold on its address: the device's packets for it queue here until its lane
/// serves them.
pub(crate) struct Claim {
    address: Ipv6Addr,
    queued: mpsc::Receiver<Vec<u8>>,
    peers: Peers,
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.peers.lock().unwrap().remove(&self.address);
    }
}

/// One session's L3 mode, shared by its requests and its streams.
#[derive(Clone, Default)]
pub(crate) struct SessionL3(Arc<Mutex<Option<Claim>>>);

impl SessionL3 {
    /// Whether the session may set the VPN up again, letting go of what it holds.
    pub(crate) fn renew(&self) -> bool {
        *self.0.lock().unwrap() = None;
        true
    }

    pub(crate) fn hold(&self, claim: Claim) {
        *self.0.lock().unwrap() = Some(claim);
    }

    /// The claim for the session's lane.
    pub(crate) fn take(&self) -> Option<Claim> {
        self.0.lock().unwrap().take()
    }
}

/// The session's own end of [`SessionL3`].
pub(crate) struct Owned(pub(crate) SessionL3);

struct Peer {
    session: u32,
    packets: mpsc::Sender<Vec<u8>>,
}

/// The device and who is on it.
pub(crate) struct Hub {
    device: PacketDevice,
    peers: Peers,
    reader: AbortHandle,
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

impl Hub {
    /// Reads `device` in the background, handing each packet to the session it is for.
    pub(crate) fn start(device: PacketDevice) -> Arc<Hub> {
        let peers = Peers::default();
        let reader = tokio::spawn(route(device.clone(), peers.clone())).abort_handle();
        Arc::new(Hub {
            device,
            peers,
            reader,
        })
    }

    /// The device's own MTU, when it has said one.
    pub(crate) fn mtu(&self) -> Option<usize> {
        Some(self.device.mtu()).filter(|mtu| *mtu > 0)
    }

    /// Claim `address` for one session.
    pub(crate) fn claim(&self, address: Ipv6Addr) -> Option<Claim> {
        let (packets, queued) = mpsc::channel(SESSION_QUEUE);
        let peer = Peer {
            session: 0,
            packets,
        };
        self.peers.lock().unwrap().insert(address, peer);
        Some(Claim {
            address,
            queued,
            peers: self.peers.clone(),
        })
    }

    /// Hands `packet` to the device; a full queue drops it, as a router would.
    fn deliver(&self, packet: Vec<u8>) -> bool {
        self.device.incoming().try_send(packet).is_ok()
    }

    /// Carry session `session`'s packets, whose source is `address`, until its lane ends or a
    /// reload takes the mode away.
    pub(crate) async fn serve(
        &self,
        mut lane: Lane,
        session: u32,
        address: Ipv6Addr,
        mut policy: LivePolicy,
        log: &Logger,
        prefix: &str,
    ) {
        let (packets, mut queued) = mpsc::channel(SESSION_QUEUE);
        let peer = Peer { session, packets };
        self.peers.lock().unwrap().insert(address, peer);
        let sources = Sources::new(vec![Prefix::host(IpAddr::V6(address))]);
        let mut engine = Engine::new(sources, Protocols::default(), Limits::default());
        let (mut sent, mut received, mut dropped) = (0u64, 0u64, 0u64);
        info!(log, "{prefix}: L3 lane open");
        while policy.l3() {
            tokio::select! {
                packet = lane.recv() => {
                    let Some(packet) = packet else { break };
                    let now = Instant::now();
                    match engine.from_peer(&packet) {
                        Ok(parsed) if policy.admits_l3(&parsed) => {
                            engine.record_outbound(&parsed, now);
                            if self.deliver(packet.into()) {
                                sent += 1;
                            } else {
                                dropped += 1;
                            }
                        }
                        _ => dropped += 1,
                    }
                }
                packet = queued.recv() => {
                    let Some(packet) = packet else { break };
                    // No `reach` rule opens a flow toward a client yet (0019 §6 check 5).
                    if engine.to_peer(&packet, Instant::now(), |_| false).is_err() {
                        dropped += 1;
                        continue;
                    }
                    let (outcome, answer) = send_or_answer(&lane, &packet);
                    if let Some(answer) = answer {
                        self.deliver(answer);
                    }
                    match outcome {
                        Sent::Sent => received += 1,
                        Sent::TooBig => dropped += 1,
                        Sent::Closed => break,
                    }
                }
                () = policy.reloaded() => {}
            }
        }
        let mut peers = self.peers.lock().unwrap();
        if peers.get(&address).is_some_and(|p| p.session == session) {
            peers.remove(&address);
        }
        info!(
            log,
            "{prefix}: L3 lane closed (sent {sent}, received {received}, dropped {dropped})"
        );
    }
}

/// Hands each packet of the device to the session whose address it is for.
async fn route(device: PacketDevice, peers: Peers) {
    let mut packets = device.outgoing().lock().await;
    while let Some(packet) = packets.recv().await {
        let Some(dst) = destination(&packet) else {
            continue;
        };
        if let Some(peer) = peers.lock().unwrap().get(&dst) {
            let _ = peer.packets.try_send(packet);
        }
    }
}

/// The destination of an IPv6 packet.
fn destination(packet: &[u8]) -> Option<Ipv6Addr> {
    let bytes: [u8; 16] = packet.get(24..40)?.try_into().ok()?;
    (packet[0] >> 4 == 6).then(|| Ipv6Addr::from(bytes))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::packet_device;

    fn address() -> Ipv6Addr {
        "fd00::2".parse().unwrap()
    }

    /// An IPv6 header alone, to `dst`: all the device's reader looks at.
    fn ipv6_to(dst: Ipv6Addr) -> Vec<u8> {
        let mut packet = vec![0u8; 40];
        packet[0] = 0x60;
        packet[24..].copy_from_slice(&dst.octets());
        packet
    }

    /// Two sessions of one identity have the same address: the second gets no claim, and the
    /// first keeps the device's packets.
    #[tokio::test]
    async fn an_address_has_one_claim_at_a_time() {
        let (device, end) = packet_device(4);
        let hub = Hub::start(device);
        let mut first = hub.claim(address()).expect("free");
        assert!(hub.claim(address()).is_none(), "taken");
        let packet = ipv6_to(address());
        end.to_tunnel.send(packet.clone()).await.unwrap();
        let got = tokio::time::timeout(Duration::from_secs(5), first.queued.recv()).await;
        assert_eq!(got.expect("in time"), Some(packet));
        drop(first);
        assert!(hub.claim(address()).is_some(), "free again");
    }

    /// A session has one lane: once it is taken, no setup may grant another.
    #[tokio::test]
    async fn a_session_is_granted_l3_once() {
        let (device, _end) = packet_device(4);
        let hub = Hub::start(device);
        let session = SessionL3::default();
        assert!(session.renew());
        session.hold(hub.claim(address()).expect("free"));
        assert!(session.renew(), "set up again before its lane");
        session.hold(hub.claim(address()).expect("the old claim was let go"));
        let _lane = session.take().expect("held");
        assert!(session.take().is_none(), "one lane");
        assert!(!session.renew(), "no second grant");
    }

    /// A session that ends before its lane opens frees its address.
    #[tokio::test]
    async fn the_end_of_a_session_frees_its_address() {
        let (device, _end) = packet_device(4);
        let hub = Hub::start(device);
        let session = SessionL3::default();
        let owner = Owned(session.clone());
        session.hold(hub.claim(address()).expect("free"));
        drop(owner);
        assert!(hub.claim(address()).is_some(), "freed");
        assert!(session.take().is_none());
    }
}
