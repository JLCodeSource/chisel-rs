//! VPN mode on the client (decision 0007 §2.1, §2.2, §2.4): once `config` has agreed `vpn`,
//! ask for routes with `vpn-setup@D`, then carry the packet device's packets over the
//! session's one `vpn-packets@D` channel. The device stands in for the userspace engine
//! (crs-10g.3) and the TUN adapters; its other end is the embedder's.
//!
//! Not yet a stable API: the embedding API (0007 §9) settles with crs-10g.2.4.

use std::sync::{Arc, Mutex};

use chisel_core::extensions::Extensions;
use chisel_core::log::Logger;
use chisel_core::vpn::{
    CAPABILITY, FrameReader, MIN_PACKET, PACKETS, Prefix, SETUP, SetupRequest, encode_frame,
    wire_name,
};
use russh::GlobalRequestReply;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

use crate::log::{debug, info};

use crate::connect::Handler;

/// One SSH connection to the server.
type Session = russh::client::Handle<Handler>;

/// The server agreed no `vpn` (0007 §2.4): the VPN fails, plain remotes keep running.
pub const NOT_NEGOTIATED: &str =
    "server did not negotiate the vpn extension (Go chisel, or chisel-rs without --extended --vpn)";

/// What the server granted (0007 §2.1).
pub use chisel_core::vpn::SetupReply as VpnSetup;

/// A client's VPN settings (0007 §9). An extension setting: needs `extended`.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct VpnConfig {
    /// The prefixes to ask for, such as `10.0.0.0/8`; empty asks for all the server allows.
    pub routes: Vec<String>,
    /// The packet device's MTU; `0` for none.
    pub mtu: usize,
    /// Where the VPN's packets come from and go to.
    pub device: PacketDevice,
}

impl VpnConfig {
    /// A VPN over `device`, asking for every route the server allows.
    pub fn new(device: PacketDevice) -> VpnConfig {
        VpnConfig {
            routes: Vec::new(),
            mtu: 0,
            device,
        }
    }
}

/// The client's end of a packet device: whole IPv4/IPv6 packets in and out. It outlives
/// connections: each connection's packet channel takes it over in turn.
#[derive(Clone)]
pub struct PacketDevice {
    to_tunnel: Arc<tokio::sync::Mutex<mpsc::Receiver<Vec<u8>>>>,
    from_tunnel: mpsc::Sender<Vec<u8>>,
}

impl std::fmt::Debug for PacketDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PacketDevice")
    }
}

/// The other end of a [`PacketDevice`]: packets for the tunnel go into `to_tunnel`, packets
/// from it arrive on `from_tunnel`.
pub struct DeviceEnd {
    pub to_tunnel: mpsc::Sender<Vec<u8>>,
    pub from_tunnel: mpsc::Receiver<Vec<u8>>,
}

/// A packet device whose queues hold `capacity` packets each way; beyond that, packets
/// from the tunnel are dropped (0007 §5).
pub fn packet_device(capacity: usize) -> (PacketDevice, DeviceEnd) {
    let (to_tunnel, from_device) = mpsc::channel(capacity);
    let (to_device, from_tunnel) = mpsc::channel(capacity);
    (
        PacketDevice {
            to_tunnel: Arc::new(tokio::sync::Mutex::new(from_device)),
            from_tunnel: to_device,
        },
        DeviceEnd {
            to_tunnel,
            from_tunnel,
        },
    )
}

/// What a packet channel carried, for its closing log line.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Counts {
    /// Packets from the device written to the server.
    pub sent: u64,
    /// Packets from the server handed to the device.
    pub received: u64,
    /// Packets dropped: outside 20..=MTU, or a full device queue.
    pub dropped: u64,
}

/// The client's VPN across connections.
#[derive(Debug)]
pub(crate) struct Vpn {
    routes: Vec<Prefix>,
    mtu: usize,
    device: PacketDevice,
    /// The current connection's outcome: `None` while (re)connecting.
    state: Mutex<Option<Result<VpnSetup, String>>>,
    log: Logger,
}

impl Vpn {
    /// The VPN of `config`; `Err` names an invalid route.
    pub(crate) fn new(config: &VpnConfig, log: Logger) -> Result<Vpn, String> {
        let routes = config
            .routes
            .iter()
            .map(|r| r.parse().map_err(|e| format!("vpn route: {e}")))
            .collect::<Result<_, _>>()?;
        Ok(Vpn {
            routes,
            mtu: config.mtu,
            device: config.device.clone(),
            state: Mutex::new(None),
            log,
        })
    }

    fn set(&self, state: Option<Result<VpnSetup, String>>) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = state;
    }

    /// `vpn-setup@D` (§2.1): what the server grants, or why there is no VPN.
    async fn setup(&self, session: &Session, agreed: &Extensions) -> Result<VpnSetup, String> {
        let domain = agreed
            .version(CAPABILITY.name)
            .and(agreed.domain())
            .ok_or(NOT_NEGOTIATED)?;
        let request = SetupRequest {
            routes: self.routes.clone(),
            mtu: self.mtu,
        };
        let request = serde_json::to_vec(&request).expect("serialises");
        let reply = session
            .global_request(wire_name(SETUP, domain), &request)
            .await
            .map_err(|e| format!("vpn-setup: {e}"))?;
        match reply {
            GlobalRequestReply::Success(payload) => serde_json::from_slice(&payload)
                .map_err(|e| format!("vpn-setup: invalid reply: {e}")),
            GlobalRequestReply::Failure(why) => Err(format!(
                "vpn-setup refused: {}",
                String::from_utf8_lossy(&why)
            )),
        }
    }

    /// The current connection's outcome, for [`crate::Client::vpn`].
    pub(crate) fn state(&self) -> Option<Result<VpnSetup, String>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Set the VPN up on a connection that agreed `agreed`, then serve its packet channel
    /// until the connection ends.
    pub(crate) async fn run(self: Arc<Self>, session: Arc<Session>, agreed: Extensions) {
        let fail = |e: String| {
            info!(self.log, "VPN: {e}");
            self.set(Some(Err(e)));
        };
        let setup = match self.setup(&session, &agreed).await {
            Ok(setup) => setup,
            Err(e) => return fail(e),
        };
        let routes: Vec<String> = setup.routes.iter().map(|r| r.to_string()).collect();
        info!(
            self.log,
            "VPN: routes {} (mtu {})",
            if routes.is_empty() {
                "none".into()
            } else {
                routes.join(", ")
            },
            setup.mtu
        );
        let mtu = setup.mtu;
        self.set(Some(Ok(setup)));
        // `setup` succeeded, so `vpn` was agreed with a domain.
        let domain = agreed.domain().unwrap_or_default();
        match session
            .channel_open_custom(wire_name(PACKETS, domain), &[][..])
            .await
        {
            Ok(channel) => {
                pump(channel.into_stream(), mtu, &self.device, &self.log).await;
            }
            Err(e) => fail(format!("vpn-packets: {e}")),
        }
    }

    /// The connection ended.
    pub(crate) fn disconnected(&self) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// Serve one packet channel: the device's packets to the server, framed, and the server's
/// frames to the device, until either side ends it or a frame is malformed.
pub(crate) async fn pump<S>(stream: S, mtu: usize, device: &PacketDevice, log: &Logger) -> Counts
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (mut from_server, mut to_server) = tokio::io::split(stream);
    let mut from_device = device.to_tunnel.lock().await;
    let mut frames = FrameReader::new(mtu);
    let (mut buf, mut out) = (vec![0u8; 16 * 1024], Vec::new());
    let mut counts = Counts::default();
    'serve: loop {
        tokio::select! {
            read = from_server.read(&mut buf) => {
                let n = match read {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                frames.push(&buf[..n]);
                loop {
                    match frames.next_packet() {
                        // Never wait for the device: a full queue drops (§5).
                        Ok(Some(packet)) => match device.from_tunnel.try_send(packet) {
                            Ok(()) => counts.received += 1,
                            Err(_) => counts.dropped += 1,
                        },
                        Ok(None) => break,
                        Err(e) => {
                            debug!(log, "VPN: {e}; closing the packet channel");
                            break 'serve;
                        }
                    }
                }
            }
            packet = from_device.recv() => match packet {
                None => break,
                Some(p) if !(MIN_PACKET..=mtu).contains(&p.len()) => counts.dropped += 1,
                Some(p) => {
                    out.clear();
                    encode_frame(&p, &mut out);
                    if to_server.write_all(&out).await.is_err() {
                        break;
                    }
                    counts.sent += 1;
                }
            },
        }
    }
    let _ = to_server.shutdown().await;
    debug!(
        log,
        "VPN: packet channel closed (sent {}, received {}, dropped {})",
        counts.sent,
        counts.received,
        counts.dropped
    );
    counts
}

#[cfg(test)]
mod tests {
    use super::*;
    use chisel_core::vpn::encode_frame;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn packet(len: usize, fill: u8) -> Vec<u8> {
        let mut p = vec![fill; len];
        p[0] = 0x45;
        p
    }

    fn frames(packets: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::new();
        for p in packets {
            encode_frame(p, &mut out);
        }
        out
    }

    struct Running {
        server: tokio::io::DuplexStream,
        end: DeviceEnd,
        pumped: tokio::task::JoinHandle<Counts>,
    }

    fn run(mtu: usize, capacity: usize) -> Running {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (device, end) = packet_device(capacity);
        let pumped =
            tokio::spawn(async move { pump(client, mtu, &device, crate::log::stderr()).await });
        Running {
            server,
            end,
            pumped,
        }
    }

    /// §2.2: the device's packets reach the server as frames.
    #[tokio::test]
    async fn device_packets_reach_the_server_framed() {
        let mut r = run(1400, 8);
        let (a, b) = (packet(20, 1), packet(1400, 2));
        r.end.to_tunnel.send(a.clone()).await.unwrap();
        r.end.to_tunnel.send(b.clone()).await.unwrap();
        let want = frames(&[a, b]);
        let mut got = vec![0u8; want.len()];
        r.server.read_exact(&mut got).await.unwrap();
        assert_eq!(got, want);
    }

    /// §2.2, §6: a packet outside 20..=MTU from the device is dropped, not sent.
    #[tokio::test]
    async fn device_packets_outside_the_mtu_are_dropped() {
        let mut r = run(1300, 8);
        for p in [packet(19, 1), packet(1301, 2), packet(64, 3)] {
            r.end.to_tunnel.send(p).await.unwrap();
        }
        let want = frames(&[packet(64, 3)]);
        let mut got = vec![0u8; want.len()];
        r.server.read_exact(&mut got).await.unwrap();
        assert_eq!(got, want);
        drop(r.server);
        let counts = r.pumped.await.unwrap();
        assert_eq!((counts.sent, counts.dropped), (1, 2));
    }

    /// §2.2: the server's frames reach the device, however they are split.
    #[tokio::test]
    async fn server_frames_reach_the_device() {
        let mut r = run(1400, 8);
        let (a, b) = (packet(28, 1), packet(100, 2));
        let stream = frames(&[a.clone(), b.clone()]);
        for chunk in stream.chunks(7) {
            r.server.write_all(chunk).await.unwrap();
        }
        assert_eq!(r.end.from_tunnel.recv().await, Some(a));
        assert_eq!(r.end.from_tunnel.recv().await, Some(b));
    }

    /// §5: when the device does not keep up, the server's packets are dropped, never waited
    /// for.
    #[tokio::test]
    async fn a_full_device_queue_drops_packets() {
        let mut r = run(1400, 4);
        let burst = vec![packet(28, 1); 10];
        r.server.write_all(&frames(&burst)).await.unwrap();
        r.server.shutdown().await.unwrap();
        drop(r.server);
        let counts = tokio::time::timeout(Duration::from_secs(5), r.pumped)
            .await
            .expect("the pump ends with the channel")
            .unwrap();
        assert_eq!((counts.received, counts.dropped), (4, 6));
        let mut reached = 0;
        while r.end.from_tunnel.try_recv().is_ok() {
            reached += 1;
        }
        assert_eq!(reached, 4);
    }

    /// §2.2: a frame length outside 20..=MTU from the server ends the channel.
    #[tokio::test]
    async fn a_framing_error_ends_the_channel() {
        let mut r = run(1400, 8);
        r.server.write_all(&1401u32.to_be_bytes()).await.unwrap();
        let ended = tokio::time::timeout(Duration::from_secs(5), r.pumped).await;
        assert!(ended.is_ok(), "the channel stayed open");
    }

    /// The device outlives a connection: the next connection's channel takes it over.
    #[tokio::test]
    async fn the_device_passes_to_the_next_channel() {
        let (device, end) = packet_device(8);
        for round in 0..2u8 {
            let (client, mut server) = tokio::io::duplex(64 * 1024);
            let d = device.clone();
            let pumped =
                tokio::spawn(async move { pump(client, 1400, &d, crate::log::stderr()).await });
            let p = packet(20, round);
            end.to_tunnel.send(p.clone()).await.unwrap();
            let want = frames(&[p]);
            let mut got = vec![0u8; want.len()];
            server.read_exact(&mut got).await.unwrap();
            assert_eq!(got, want, "round {round}");
            drop(server);
            pumped.await.unwrap();
        }
    }

    #[test]
    fn routes_must_be_prefixes() {
        let (device, _end) = packet_device(1);
        let mut config = VpnConfig::new(device);
        config.routes = vec!["10.0.0.0/8".into(), "fd00::/8".into()];
        assert!(Vpn::new(&config, crate::log::stderr().clone()).is_ok());
        config.routes = vec!["10.0.0.1/8".into()];
        assert_eq!(
            Vpn::new(&config, crate::log::stderr().clone()).err(),
            Some(
                "vpn route: invalid prefix \"10.0.0.1/8\": address has bits set beyond the prefix length"
                    .to_string()
            )
        );
    }
}
