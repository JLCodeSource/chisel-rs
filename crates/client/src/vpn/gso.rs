//! Offloaded TUN frames (crs-obsp): a TUN opened with `IFF_VNET_HDR` reads and writes a
//! 10-byte `virtio_net_hdr` before each packet, and the kernel may hand over (and accept) one
//! large TCP packet in place of many MTU-sized ones (GSO, "TSO" for the app's own TCP, GRO on
//! the way back). This module is the pure part: [`split_frame`] turns a frame read from the
//! device into the ordinary packets the engine understands, and [`coalesce`] turns the
//! engine's packets into frames, merging runs of one flow's data segments into one large one.
//! No I/O and no `unsafe` here; `tun.rs` does the reads and writes.

/// The length of the `virtio_net_hdr` that leads each frame.
pub(crate) const VNET_HDR_LEN: usize = 10;

/// `VIRTIO_NET_HDR_F_NEEDS_CSUM`: the checksum at `csum_start + csum_offset` is partial.
pub(crate) const F_NEEDS_CSUM: u8 = 1;
pub(crate) const GSO_NONE: u8 = 0;
pub(crate) const GSO_TCPV4: u8 = 1;
pub(crate) const GSO_TCPV6: u8 = 4;

/// Why a frame could not be turned into packets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FrameError {
    /// Shorter than the header, or the header names bytes the packet does not have.
    Truncated,
    /// A GSO type this module does not split (only TCP over IPv4 and IPv6 are offered).
    Unsupported(u8),
    /// The packet is not a well-formed IPv4/IPv6 + TCP packet.
    Malformed,
}

/// The `virtio_net_hdr` of one frame, in the device's (native) byte order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct VnetHdr {
    pub flags: u8,
    pub gso_type: u8,
    pub hdr_len: u16,
    pub gso_size: u16,
    pub csum_start: u16,
    pub csum_offset: u16,
}

impl VnetHdr {
    /// The header at the start of `frame`, if it is long enough.
    pub(crate) fn parse(frame: &[u8]) -> Option<VnetHdr> {
        let _ = frame;
        todo!("VnetHdr::parse")
    }

    /// The header as it leads a frame.
    pub(crate) fn encode(&self) -> [u8; VNET_HDR_LEN] {
        todo!("VnetHdr::encode")
    }
}

/// The packets in `frame` (a `virtio_net_hdr` and a packet read from the device): one
/// packet per GSO segment, each with complete checksums, so the engine never sees an
/// offload.
pub(crate) fn split_frame(frame: &[u8]) -> Result<Vec<Vec<u8>>, FrameError> {
    let _ = frame;
    todo!("split_frame")
}

/// Frames for `packets`, in order: each run of one flow's contiguous TCP data segments
/// becomes one GSO frame, and every other packet a frame of its own with an empty header.
pub(crate) fn coalesce(packets: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    let _ = packets;
    todo!("coalesce")
}

#[cfg(test)]
mod tests {
    use super::*;
    use smoltcp::wire::{
        IpAddress, IpProtocol, Ipv4Address, Ipv4Packet, Ipv6Address, Ipv6Packet, TcpPacket,
    };

    const V4: (Ipv4Address, Ipv4Address) = (
        Ipv4Address::new(100, 64, 0, 1),
        Ipv4Address::new(100, 64, 0, 2),
    );
    const V6: (Ipv6Address, Ipv6Address) = (
        Ipv6Address::new(0xfd00, 0, 0, 0, 0, 0, 0, 1),
        Ipv6Address::new(0xfd00, 0, 0, 0, 0, 0, 0, 2),
    );

    /// An IPv4 TCP packet with `payload`, at sequence number `seq`, with valid checksums.
    fn tcp4(seq: u32, flags: u8, payload: &[u8]) -> Vec<u8> {
        let total = 20 + 20 + payload.len();
        let mut p = vec![0u8; total];
        p[0] = 0x45;
        p[2..4].copy_from_slice(&(total as u16).to_be_bytes());
        p[4..6].copy_from_slice(&((seq / 1448) as u16).to_be_bytes());
        p[6] = 0x40;
        p[8] = 64;
        p[9] = 6;
        p[12..16].copy_from_slice(&V4.0.octets());
        p[16..20].copy_from_slice(&V4.1.octets());
        fill_tcp(&mut p[20..], seq, flags, payload);
        Ipv4Packet::new_unchecked(&mut p[..]).fill_checksum();
        TcpPacket::new_unchecked(&mut p[20..])
            .fill_checksum(&IpAddress::Ipv4(V4.0), &IpAddress::Ipv4(V4.1));
        p
    }

    fn tcp6(seq: u32, flags: u8, payload: &[u8]) -> Vec<u8> {
        let mut p = vec![0u8; 40 + 20 + payload.len()];
        p[0] = 0x60;
        p[4..6].copy_from_slice(&((20 + payload.len()) as u16).to_be_bytes());
        p[6] = 6;
        p[7] = 64;
        p[8..24].copy_from_slice(&V6.0.octets());
        p[24..40].copy_from_slice(&V6.1.octets());
        fill_tcp(&mut p[40..], seq, flags, payload);
        TcpPacket::new_unchecked(&mut p[40..])
            .fill_checksum(&IpAddress::Ipv6(V6.0), &IpAddress::Ipv6(V6.1));
        p
    }

    fn fill_tcp(t: &mut [u8], seq: u32, flags: u8, payload: &[u8]) {
        t[0..2].copy_from_slice(&40000u16.to_be_bytes());
        t[2..4].copy_from_slice(&443u16.to_be_bytes());
        t[4..8].copy_from_slice(&seq.to_be_bytes());
        t[8..12].copy_from_slice(&7u32.to_be_bytes());
        t[12] = 5 << 4;
        t[13] = flags;
        t[14..16].copy_from_slice(&1024u16.to_be_bytes());
        t[20..].copy_from_slice(payload);
    }

    const ACK: u8 = 0x10;
    const PSH: u8 = 0x08;
    const FIN: u8 = 0x01;

    fn data(len: usize, seed: u8) -> Vec<u8> {
        (0..len).map(|i| seed.wrapping_add(i as u8)).collect()
    }

    fn frame(hdr: VnetHdr, packet: &[u8]) -> Vec<u8> {
        let mut f = hdr.encode().to_vec();
        f.extend_from_slice(packet);
        f
    }

    fn plain(packet: &[u8]) -> Vec<u8> {
        frame(VnetHdr::default(), packet)
    }

    fn assert_valid4(p: &[u8]) {
        assert!(Ipv4Packet::new_checked(p).unwrap().verify_checksum(), "ip");
        let ip = Ipv4Packet::new_checked(p).unwrap();
        let tcp = TcpPacket::new_checked(ip.payload()).unwrap();
        assert!(
            tcp.verify_checksum(&IpAddress::Ipv4(V4.0), &IpAddress::Ipv4(V4.1)),
            "tcp"
        );
    }

    fn assert_valid6(p: &[u8]) {
        let ip = Ipv6Packet::new_checked(p).unwrap();
        assert_eq!(ip.next_header(), IpProtocol::Tcp);
        let tcp = TcpPacket::new_checked(ip.payload()).unwrap();
        assert!(
            tcp.verify_checksum(&IpAddress::Ipv6(V6.0), &IpAddress::Ipv6(V6.1)),
            "tcp"
        );
    }

    fn seq(p: &[u8], at: usize) -> u32 {
        u32::from_be_bytes(p[at + 4..at + 8].try_into().unwrap())
    }

    #[test]
    fn the_header_is_ten_bytes_in_native_order() {
        let hdr = VnetHdr {
            flags: F_NEEDS_CSUM,
            gso_type: GSO_TCPV4,
            hdr_len: 40,
            gso_size: 1448,
            csum_start: 20,
            csum_offset: 16,
        };
        let bytes = hdr.encode();
        assert_eq!(bytes.len(), VNET_HDR_LEN);
        assert_eq!(bytes[..2], [1, 1]);
        assert_eq!(bytes[2..4], 40u16.to_ne_bytes());
        assert_eq!(bytes[4..6], 1448u16.to_ne_bytes());
        assert_eq!(bytes[6..8], 20u16.to_ne_bytes());
        assert_eq!(bytes[8..10], 16u16.to_ne_bytes());
        assert_eq!(VnetHdr::parse(&bytes), Some(hdr));
        assert_eq!(VnetHdr::parse(&bytes[..9]), None);
    }

    #[test]
    fn a_plain_frame_is_its_packet() {
        let packet = tcp4(1, ACK, &data(100, 1));
        assert_eq!(split_frame(&plain(&packet)), Ok(vec![packet]));
    }

    #[test]
    fn a_short_frame_is_refused() {
        assert_eq!(split_frame(&[0; 4]), Err(FrameError::Truncated));
        let hdr = VnetHdr {
            gso_type: GSO_TCPV4,
            hdr_len: 400,
            gso_size: 100,
            ..VnetHdr::default()
        };
        let packet = tcp4(1, ACK, &data(100, 1));
        assert_eq!(split_frame(&frame(hdr, &packet)), Err(FrameError::Truncated));
    }

    #[test]
    fn an_unknown_gso_type_is_refused() {
        let hdr = VnetHdr {
            gso_type: 3,
            ..VnetHdr::default()
        };
        let packet = tcp4(1, ACK, &data(10, 1));
        assert_eq!(
            split_frame(&frame(hdr, &packet)),
            Err(FrameError::Unsupported(3))
        );
    }

    /// The device's partial checksum (the pseudo-header sum in the field, the rest left to
    /// us) is completed.
    #[test]
    fn a_partial_checksum_is_completed() {
        let mut packet = tcp4(1, ACK, &data(100, 1));
        // The device leaves only the folded pseudo-header sum in the checksum field.
        let (pseudo, _) = pseudo_sum4(&packet, packet.len() - 20);
        packet[36..38].copy_from_slice(&pseudo.to_be_bytes());
        let hdr = VnetHdr {
            flags: F_NEEDS_CSUM,
            csum_start: 20,
            csum_offset: 16,
            ..VnetHdr::default()
        };
        let packets = split_frame(&frame(hdr, &packet)).unwrap();
        assert_eq!(packets.len(), 1);
        assert_valid4(&packets[0]);
        assert_eq!(packets[0][40..], packet[40..]);
    }

    /// The raw (not complemented) folded sum of the IPv4 pseudo-header: what a device leaves
    /// in a partial checksum.
    fn pseudo_sum4(packet: &[u8], tcp_len: usize) -> (u16, ()) {
        let mut sum = 6u32 + tcp_len as u32;
        for w in packet[12..20].chunks(2) {
            sum += u32::from(u16::from_be_bytes([w[0], w[1]]));
        }
        while sum > 0xffff {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        (sum as u16, ())
    }

    /// Three full segments and a short one, with PSH and FIN only on the last, as the kernel
    /// builds a TSO packet.
    #[test]
    fn a_tso4_frame_splits_into_its_segments() {
        let body = data(1448 * 3 + 500, 9);
        let whole = tcp4(1000, ACK | PSH | FIN, &body);
        let hdr = VnetHdr {
            flags: F_NEEDS_CSUM,
            gso_type: GSO_TCPV4,
            hdr_len: 40,
            gso_size: 1448,
            csum_start: 20,
            csum_offset: 16,
        };
        let packets = split_frame(&frame(hdr, &whole)).unwrap();
        assert_eq!(packets.len(), 4);
        for (i, p) in packets.iter().enumerate() {
            assert_valid4(p);
            let last = i == 3;
            let want = if last { 500 } else { 1448 };
            assert_eq!(p.len(), 40 + want, "segment {i}");
            assert_eq!(
                u16::from_be_bytes([p[2], p[3]]) as usize,
                p.len(),
                "total length"
            );
            assert_eq!(seq(p, 20), 1000 + 1448 * i as u32);
            assert_eq!(p[40..], body[i * 1448..i * 1448 + want]);
            let flags = p[33];
            assert_eq!(flags & (PSH | FIN) != 0, last, "PSH/FIN only on the last");
            assert_eq!(flags & ACK, ACK);
        }
    }

    #[test]
    fn a_tso6_frame_splits_into_its_segments() {
        let body = data(1400 * 2 + 1, 3);
        let whole = tcp6(77, ACK, &body);
        let hdr = VnetHdr {
            flags: F_NEEDS_CSUM,
            gso_type: GSO_TCPV6,
            hdr_len: 60,
            gso_size: 1400,
            csum_start: 40,
            csum_offset: 16,
        };
        let packets = split_frame(&frame(hdr, &whole)).unwrap();
        assert_eq!(packets.len(), 3);
        for (i, p) in packets.iter().enumerate() {
            assert_valid6(p);
            let want = if i == 2 { 1 } else { 1400 };
            assert_eq!(p.len(), 60 + want);
            assert_eq!(u16::from_be_bytes([p[4], p[5]]) as usize, 20 + want);
            assert_eq!(seq(p, 40), 77 + 1400 * i as u32);
        }
    }

    fn segments4(n: usize, size: usize) -> Vec<Vec<u8>> {
        (0..n)
            .map(|i| tcp4(1000 + (i * size) as u32, ACK, &data(size, i as u8)))
            .collect()
    }

    #[test]
    fn a_run_of_segments_is_one_gso_frame() {
        let mut packets = segments4(4, 1448);
        packets.push(tcp4(1000 + 4 * 1448, ACK | PSH, &data(300, 5)));
        let frames = coalesce(packets.clone());
        assert_eq!(frames.len(), 1);
        let hdr = VnetHdr::parse(&frames[0]).unwrap();
        assert_eq!(hdr.gso_type, GSO_TCPV4);
        assert_eq!(hdr.flags, F_NEEDS_CSUM);
        assert_eq!((hdr.hdr_len, hdr.gso_size), (40, 1448));
        assert_eq!((hdr.csum_start, hdr.csum_offset), (20, 16));
        let whole = &frames[0][VNET_HDR_LEN..];
        assert_eq!(whole.len(), 40 + 4 * 1448 + 300);
        assert_eq!(
            u16::from_be_bytes([whole[2], whole[3]]) as usize,
            whole.len()
        );
        assert!(Ipv4Packet::new_checked(whole).unwrap().verify_checksum());
        // The kernel's segmentation, which is ours, gives the packets back.
        assert_eq!(split_frame(&frames[0]).unwrap(), packets);
    }

    #[test]
    fn a_run_of_ipv6_segments_is_one_gso_frame() {
        let packets: Vec<_> = (0..3)
            .map(|i| tcp6(5 + i * 1000, ACK, &data(1000, i as u8)))
            .collect();
        let frames = coalesce(packets.clone());
        assert_eq!(frames.len(), 1);
        let hdr = VnetHdr::parse(&frames[0]).unwrap();
        assert_eq!(hdr.gso_type, GSO_TCPV6);
        assert_eq!((hdr.hdr_len, hdr.gso_size), (60, 1000));
        assert_eq!((hdr.csum_start, hdr.csum_offset), (40, 16));
        assert_eq!(split_frame(&frames[0]).unwrap(), packets);
    }

    #[test]
    fn a_lone_packet_is_a_plain_frame() {
        let p = tcp4(1, ACK, &data(1448, 1));
        assert_eq!(coalesce(vec![p.clone()]), vec![plain(&p)]);
        assert_eq!(coalesce(vec![]), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn a_pure_ack_is_never_merged() {
        let a = tcp4(1, ACK, &[]);
        assert_eq!(coalesce(vec![a.clone(), a.clone()]).len(), 2);
    }

    #[test]
    fn a_gap_in_the_sequence_ends_the_run() {
        let mut p = segments4(3, 1000);
        p[2] = tcp4(9000, ACK, &data(1000, 1));
        let frames = coalesce(p);
        assert_eq!(frames.len(), 2);
        assert_eq!(VnetHdr::parse(&frames[0]).unwrap().gso_type, GSO_TCPV4);
        assert_eq!(VnetHdr::parse(&frames[1]).unwrap().gso_type, GSO_NONE);
    }

    #[test]
    fn push_and_fin_end_a_run_after_their_segment() {
        let p = vec![
            tcp4(0, ACK, &data(1000, 0)),
            tcp4(1000, ACK | PSH, &data(1000, 1)),
            tcp4(2000, ACK, &data(1000, 2)),
        ];
        let frames = coalesce(p);
        assert_eq!(frames.len(), 2, "the PSH segment closes the first run");
        assert_eq!(frames[0].len(), VNET_HDR_LEN + 40 + 2000);
    }

    #[test]
    fn a_short_segment_ends_the_run_after_itself() {
        let p = vec![
            tcp4(0, ACK, &data(1000, 0)),
            tcp4(1000, ACK, &data(400, 1)),
            tcp4(1400, ACK, &data(1000, 2)),
        ];
        let frames = coalesce(p);
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].len(), VNET_HDR_LEN + 40 + 1400);
    }

    #[test]
    fn a_larger_segment_does_not_join_a_run() {
        let p = vec![
            tcp4(0, ACK, &data(500, 0)),
            tcp4(500, ACK, &data(1000, 1)),
        ];
        assert_eq!(coalesce(p).len(), 2);
    }

    #[test]
    fn another_flow_or_another_ack_ends_the_run() {
        let a = tcp4(0, ACK, &data(1000, 0));
        let mut other_port = tcp4(1000, ACK, &data(1000, 1));
        other_port[20..22].copy_from_slice(&40001u16.to_be_bytes());
        assert_eq!(coalesce(vec![a.clone(), other_port]).len(), 2);
        let mut other_ack = tcp4(1000, ACK, &data(1000, 1));
        other_ack[28..32].copy_from_slice(&99u32.to_be_bytes());
        assert_eq!(coalesce(vec![a, other_ack]).len(), 2);
    }

    #[test]
    fn a_run_stays_within_an_ip_packet() {
        let packets = segments4(60, 1448);
        let frames = coalesce(packets.clone());
        assert!(frames.len() >= 2);
        for f in &frames {
            assert!(f.len() - VNET_HDR_LEN <= 65535);
        }
        let back: Vec<_> = frames
            .iter()
            .flat_map(|f| split_frame(f).unwrap())
            .collect();
        assert_eq!(back, packets);
    }

    #[test]
    fn other_traffic_passes_in_order() {
        let udp = {
            let mut p = vec![0u8; 28];
            p[0] = 0x45;
            p[2..4].copy_from_slice(&28u16.to_be_bytes());
            p[9] = 17;
            p
        };
        let a = tcp4(0, ACK, &data(1000, 0));
        let b = tcp4(1000, ACK, &data(1000, 1));
        let frames = coalesce(vec![a, udp.clone(), b]);
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[1], plain(&udp));
    }
}
