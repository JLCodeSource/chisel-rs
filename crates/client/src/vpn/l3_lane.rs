//! The client's end of the L3 mode (decision 0019 §2, §7): its packet device and the session's
//! lane. A packet over the lane's budget is answered with "packet too big", so the kernel
//! behind the device lowers its path MTU. A lost lane drops packets until the session ends:
//! the mode never changes mid-session (§3).

use std::net::IpAddr;
use std::time::Instant;

use chisel_core::log::Logger;
use chisel_core::vpn::l3::LANE;
use chisel_tunnel::l3::{ErrorLimit, Parsed, Protocols, below_minimum, parse, send_or_answer};
use chisel_tunnel::quic_flows::Lane;
use chisel_tunnel::quic_flows::Sent;

use super::{PacketDevice, VpnSetup};
use crate::connect::QuicSlot;
use crate::log::info;

/// ICMPv6 types below this are errors, which routers on the way send from their own address.
const ICMPV6_INFORMATIONAL: u8 = 128;

/// Opens the session's lane on its attached QUIC connection.
pub(super) async fn open(quic: Option<QuicSlot>) -> Result<Lane, String> {
    let path = quic.and_then(|q| q.borrow().path());
    let path = path.ok_or("no QUIC connection is attached")?;
    path.open_lane(LANE).await.map_err(|e| match e {
        chisel_tunnel::quic::OpenError::Refused(why) => format!("lane refused: {why}"),
        chisel_tunnel::quic::OpenError::Transport(why) => format!("lane: {why}"),
    })
}

/// Whether a packet from the server is one `setup` lets reach the device: for the client's
/// own address, from a granted route or an ICMPv6 error about one.
fn admits(packet: &Parsed, setup: &VpnSetup) -> bool {
    let error = matches!(packet.icmp, Some((kind, _)) if kind < ICMPV6_INFORMATIONAL);
    setup.address6.map(IpAddr::V6) == Some(packet.dst)
        && (error || setup.routes.iter().any(|r| r.0.contains(packet.src)))
        && Protocols::default().check(packet).is_ok()
}

/// Carry `device`'s packets over `lane` and back, until the session's task ends.
pub(super) async fn run(mut lane: Lane, device: &PacketDevice, setup: &VpnSetup, log: &Logger) {
    info!(
        log,
        "VPN: L3 VPN: carrying IPv6 packets over a QUIC datagram lane (mtu {})", setup.mtu
    );
    let mut outgoing = device.outgoing().lock().await;
    let mut open = true;
    let mut errors = ErrorLimit::new(Instant::now());
    let mut narrowed = false;
    loop {
        tokio::select! {
            packet = outgoing.recv() => {
                let Some(packet) = packet else { return };
                let allow = || errors.allow(Instant::now());
                let (sent, answer) = send_or_answer(&lane, &packet, allow);
                if let Some(answer) = answer {
                    let _ = device.incoming().try_send(answer);
                }
                if !narrowed && sent == Sent::TooBig && below_minimum(&lane) {
                    narrowed = true;
                    info!(
                        log,
                        "VPN: L3 path too small for IPv6 now: packets over its datagrams are dropped"
                    );
                }
            }
            packet = lane.recv(), if open => match packet {
                Some(packet) if parse(&packet).is_ok_and(|p| admits(&p, setup)) => {
                    let _ = device.incoming().try_send(packet.into());
                }
                Some(_) => {}
                None => {
                    open = false;
                    info!(log, "VPN: L3 VPN lane lost: packets are dropped until the session ends");
                }
            },
        }
    }
}
