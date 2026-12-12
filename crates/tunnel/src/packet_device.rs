//! A packet device: the VPN's IP packets in and out of a node, as two queues. A TUN adapter,
//! an embedder's own source or a test holds the other end. Both roles take one: a client
//! (decision 0007 §8), and a server in the L3 mode (decision 0019 §4).

use std::fmt;
use std::sync::Arc;

use tokio::sync::mpsc;

/// The client's end of a packet device: whole IPv4/IPv6 packets in and out. It outlives
/// connections: each connection's packet channel takes it over in turn. Make one with
/// [`packet_device`].
#[derive(Clone)]
pub struct PacketDevice {
    to_tunnel: Arc<tokio::sync::Mutex<mpsc::Receiver<Vec<u8>>>>,
    from_tunnel: mpsc::Sender<Vec<u8>>,
    /// The device's own MTU, `0` when it has not said.
    mtu: usize,
}

impl PacketDevice {
    /// This device, saying that its own MTU is `mtu`. The TCP the client terminates for the
    /// device uses it instead of the default (1500), so a device whose MTU an admin raised
    /// carries bigger segments; `0` leaves it unsaid.
    #[must_use]
    pub fn with_mtu(self, mtu: usize) -> PacketDevice {
        PacketDevice { mtu, ..self }
    }

    /// The device's own MTU, `0` when it has not said.
    #[doc(hidden)]
    pub fn mtu(&self) -> usize {
        self.mtu
    }

    /// The packets the device sends into the VPN: for the role that carries them, which
    /// holds the lock for as long as it does.
    #[doc(hidden)]
    pub fn outgoing(&self) -> &tokio::sync::Mutex<mpsc::Receiver<Vec<u8>>> {
        &self.to_tunnel
    }

    /// Where the packets that arrive through the VPN go.
    #[doc(hidden)]
    pub fn incoming(&self) -> &mpsc::Sender<Vec<u8>> {
        &self.from_tunnel
    }
}

impl fmt::Debug for PacketDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PacketDevice")
    }
}

/// Your end of a [`PacketDevice`]: send each IPv4/IPv6 packet for the VPN into `to_tunnel`,
/// and receive the packets that arrive through it on `from_tunnel`. One packet per message,
/// with no link-layer header.
#[derive(Debug)]
pub struct DeviceEnd {
    pub to_tunnel: mpsc::Sender<Vec<u8>>,
    pub from_tunnel: mpsc::Receiver<Vec<u8>>,
}

/// A packet device whose queues hold `capacity` packets each way. When your end does not
/// keep up, packets from the tunnel are dropped, as a router would, rather than slowing the
/// connection (0007 §5).
pub fn packet_device(capacity: usize) -> (PacketDevice, DeviceEnd) {
    let (to_tunnel, from_device) = mpsc::channel(capacity);
    let (to_device, from_tunnel) = mpsc::channel(capacity);
    (
        PacketDevice {
            to_tunnel: Arc::new(tokio::sync::Mutex::new(from_device)),
            from_tunnel: to_device,
            mtu: 0,
        },
        DeviceEnd {
            to_tunnel,
            from_tunnel,
        },
    )
}
