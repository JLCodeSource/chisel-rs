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
        let b = frame.get(..VNET_HDR_LEN)?;
        let word = |at: usize| u16::from_ne_bytes([b[at], b[at + 1]]);
        Some(VnetHdr {
            flags: b[0],
            gso_type: b[1],
            hdr_len: word(2),
            gso_size: word(4),
            csum_start: word(6),
            csum_offset: word(8),
        })
    }

    /// The header as it leads a frame.
    pub(crate) fn encode(&self) -> [u8; VNET_HDR_LEN] {
        let mut b = [0u8; VNET_HDR_LEN];
        b[0] = self.flags;
        b[1] = self.gso_type;
        b[2..4].copy_from_slice(&self.hdr_len.to_ne_bytes());
        b[4..6].copy_from_slice(&self.gso_size.to_ne_bytes());
        b[6..8].copy_from_slice(&self.csum_start.to_ne_bytes());
        b[8..10].copy_from_slice(&self.csum_offset.to_ne_bytes());
        b
    }
}

/// `VIRTIO_NET_HDR_GSO_ECN`: set on top of a GSO type; it changes nothing for splitting.
const GSO_ECN: u8 = 0x80;
const TCP_FIN: u8 = 0x01;
const TCP_PSH: u8 = 0x08;
const TCP_SYN: u8 = 0x02;
const TCP_RST: u8 = 0x04;
const TCP_URG: u8 = 0x20;
const TCP_CWR: u8 = 0x80;
const PROTO_TCP: u8 = 6;
/// Where the checksum sits in a TCP header.
const TCP_CSUM: usize = 16;
/// The most an IP packet (IPv4 total length, or IPv6 payload) can hold.
const MAX_IP: usize = 65535;

/// The one's-complement sum of `data` as big-endian words (an odd last byte is padded),
/// added to `acc`, not folded.
fn sum(data: &[u8], mut acc: u64) -> u64 {
    let mut chunks = data.chunks_exact(8);
    for c in &mut chunks {
        let v = u64::from_be_bytes(c.try_into().expect("eight bytes"));
        acc += (v >> 32) + (v & 0xffff_ffff);
    }
    let rest = chunks.remainder();
    for w in rest.chunks(2) {
        acc += u64::from(u16::from_be_bytes([w[0], *w.get(1).unwrap_or(&0)]));
    }
    acc
}

/// `acc` folded to 16 bits.
fn fold(mut acc: u64) -> u16 {
    while acc > 0xffff {
        acc = (acc & 0xffff) + (acc >> 16);
    }
    acc as u16
}

/// A packet's layout: IPv4 without options, or IPv6 without extension headers, then TCP.
#[derive(Debug, Clone, Copy)]
struct Layout {
    v6: bool,
    /// The IP header's length.
    ip: usize,
    /// The TCP header's length.
    tcp: usize,
}

impl Layout {
    /// The layout of `p`, if it is an IPv4 or IPv6 TCP packet whose lengths agree.
    fn parse(p: &[u8]) -> Result<Layout, FrameError> {
        let (v6, ip) = match p.first().map(|b| b >> 4) {
            Some(4) => {
                let ip = usize::from(p[0] & 0xf) * 4;
                if ip < 20 || p.len() < ip || p[9] != PROTO_TCP {
                    return Err(FrameError::Malformed);
                }
                (false, ip)
            }
            Some(6) if p.len() >= 40 && p[6] == PROTO_TCP => (true, 40),
            _ => return Err(FrameError::Malformed),
        };
        let tcp = p.get(ip + 12).map_or(0, |b| usize::from(b >> 4) * 4);
        if tcp < 20 || p.len() < ip + tcp {
            return Err(FrameError::Malformed);
        }
        Ok(Layout { v6, ip, tcp })
    }

    fn hdr(&self) -> usize {
        self.ip + self.tcp
    }

    /// What the length field leaves out: IPv6's payload length does not count its own header.
    fn ip_overhead(&self) -> usize {
        if self.v6 { 40 } else { 0 }
    }

    /// The packet's length as its own header states it (IPv4 total length, or IPv6 payload
    /// length and the fixed header).
    fn declared_len(&self, p: &[u8]) -> usize {
        if self.v6 {
            40 + usize::from(u16::from_be_bytes([p[4], p[5]]))
        } else {
            usize::from(u16::from_be_bytes([p[2], p[3]]))
        }
    }

    /// Set `p`'s own length field to its real length, and its IPv4 header checksum.
    fn fix_ip(&self, p: &mut [u8]) {
        let len = p.len();
        if self.v6 {
            p[4..6].copy_from_slice(&((len - 40) as u16).to_be_bytes());
        } else {
            p[2..4].copy_from_slice(&(len as u16).to_be_bytes());
            p[10..12].fill(0);
            let c = !fold(sum(&p[..self.ip], 0));
            p[10..12].copy_from_slice(&c.to_be_bytes());
        }
    }

    /// The raw folded pseudo-header sum for a TCP segment of `len` bytes: what a partial
    /// checksum holds.
    fn pseudo(&self, p: &[u8], len: usize) -> u16 {
        let addrs = if self.v6 { &p[8..40] } else { &p[12..20] };
        fold(sum(addrs, u64::from(PROTO_TCP) + len as u64))
    }

    /// Set the length of `p` (a whole packet) and its checksums, IP header and TCP.
    fn finish(&self, p: &mut [u8]) {
        let len = p.len();
        self.fix_ip(p);
        let at = self.ip + TCP_CSUM;
        p[at..at + 2].fill(0);
        let c = !fold(sum(&p[self.ip..], u64::from(self.pseudo(p, len - self.ip))));
        p[at..at + 2].copy_from_slice(&c.to_be_bytes());
    }
}

/// Complete the partial checksum at `csum_start + csum_offset`: the field holds the
/// pseudo-header sum, and the sum over the rest is added to it.
fn complete_checksum(p: &mut [u8], start: usize, offset: usize) -> Result<(), FrameError> {
    let at = start + offset;
    if start > p.len() || at + 2 > p.len() {
        return Err(FrameError::Truncated);
    }
    let c = !fold(sum(&p[start..], 0));
    p[at..at + 2].copy_from_slice(&c.to_be_bytes());
    Ok(())
}

/// The packets in `frame` (a `virtio_net_hdr` and a packet read from the device): one
/// packet per GSO segment, each with complete checksums, so the engine never sees an
/// offload.
pub(crate) fn split_frame(frame: &[u8]) -> Result<Vec<Vec<u8>>, FrameError> {
    let hdr = VnetHdr::parse(frame).ok_or(FrameError::Truncated)?;
    let packet = &frame[VNET_HDR_LEN..];
    match hdr.gso_type & !GSO_ECN {
        GSO_NONE => {
            let mut p = packet.to_vec();
            if hdr.flags & F_NEEDS_CSUM != 0 {
                complete_checksum(&mut p, hdr.csum_start.into(), hdr.csum_offset.into())?;
            }
            Ok(vec![p])
        }
        GSO_TCPV4 | GSO_TCPV6 => segment(packet, &hdr),
        other => Err(FrameError::Unsupported(other)),
    }
}

/// The segments of the TCP packet `whole`, `hdr.gso_size` bytes of payload each.
fn segment(whole: &[u8], hdr: &VnetHdr) -> Result<Vec<Vec<u8>>, FrameError> {
    if usize::from(hdr.hdr_len) > whole.len() {
        return Err(FrameError::Truncated);
    }
    let layout = Layout::parse(whole)?;
    let size = usize::from(hdr.gso_size);
    if size == 0 {
        return Err(FrameError::Malformed);
    }
    let (headers, payload) = whole.split_at(layout.hdr());
    let seq0 = u32::from_be_bytes(whole[layout.ip + 4..layout.ip + 8].try_into().expect("4"));
    let id0 = u16::from_be_bytes([whole[4], whole[5]]);
    let count = payload.len().div_ceil(size).max(1);
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let chunk = &payload[(i * size).min(payload.len())..((i + 1) * size).min(payload.len())];
        let mut p = Vec::with_capacity(headers.len() + chunk.len());
        p.extend_from_slice(headers);
        p.extend_from_slice(chunk);
        let seq = seq0.wrapping_add((i * size) as u32);
        p[layout.ip + 4..layout.ip + 8].copy_from_slice(&seq.to_be_bytes());
        if !layout.v6 {
            p[4..6].copy_from_slice(&id0.wrapping_add(i as u16).to_be_bytes());
        }
        let flags = &mut p[layout.ip + 13];
        if i + 1 < count {
            *flags &= !(TCP_FIN | TCP_PSH);
        }
        if i > 0 {
            *flags &= !TCP_CWR;
        }
        layout.finish(&mut p);
        out.push(p);
    }
    Ok(out)
}

/// A run of one flow's contiguous data segments, growing into one GSO frame.
struct Run {
    /// The frame so far: an empty `virtio_net_hdr`, then the first packet and the payloads
    /// of those that joined it.
    frame: Vec<u8>,
    layout: Layout,
    /// The first segment's headers with the fields that differ between segments zeroed.
    key: Vec<u8>,
    gso_size: usize,
    next_seq: u32,
    count: usize,
    /// A segment that is short, or carries PSH or FIN, ends the run.
    closed: bool,
}

/// The headers of `p` with what may differ between a run's segments zeroed: lengths, IPv4
/// id and checksum, sequence number, PSH and FIN, and the TCP checksum.
fn run_key(p: &[u8], layout: &Layout) -> Vec<u8> {
    let mut key = p[..layout.hdr()].to_vec();
    let tcp = layout.ip;
    if layout.v6 {
        key[4..6].fill(0);
    } else {
        key[2..6].fill(0);
        key[10..12].fill(0);
    }
    key[tcp + 4..tcp + 8].fill(0);
    key[tcp + 13] &= !(TCP_FIN | TCP_PSH);
    key[tcp + TCP_CSUM..tcp + TCP_CSUM + 2].fill(0);
    key
}

impl Run {
    /// A run of `p` alone, if `p` can be part of one: an IP packet with no fragmentation
    /// and TCP data, none of SYN, RST and URG.
    fn start(p: Vec<u8>) -> Result<Run, Vec<u8>> {
        let Ok(layout) = Layout::parse(&p) else {
            return Err(p);
        };
        let flags = p[layout.ip + 13];
        let fragmented = !layout.v6 && u16::from_be_bytes([p[6], p[7]]) & 0x3fff != 0;
        let plain = layout.ip == if layout.v6 { 40 } else { 20 };
        let payload = p.len().saturating_sub(layout.hdr());
        if layout.declared_len(&p) != p.len()
            || fragmented
            || !plain
            || payload == 0
            || flags & (TCP_SYN | TCP_RST | TCP_URG) != 0
        {
            return Err(p);
        }
        let seq = u32::from_be_bytes(p[layout.ip + 4..layout.ip + 8].try_into().expect("4"));
        let key = run_key(&p, &layout);
        let mut frame = Vec::with_capacity(VNET_HDR_LEN + MAX_IP);
        frame.extend_from_slice(&[0; VNET_HDR_LEN]);
        frame.extend_from_slice(&p);
        Ok(Run {
            layout,
            key,
            gso_size: payload,
            next_seq: seq.wrapping_add(payload as u32),
            count: 1,
            closed: flags & (TCP_FIN | TCP_PSH) != 0,
            frame,
        })
    }

    /// The packet's length so far, without the frame's header.
    fn packet_len(&self) -> usize {
        self.frame.len() - VNET_HDR_LEN
    }

    /// Append `p` if it is the next segment of this run; give it back if not.
    fn push(&mut self, p: Vec<u8>) -> Result<(), Vec<u8>> {
        let l = self.layout;
        let payload = p.len().saturating_sub(l.hdr());
        let joins = !self.closed
            && Layout::parse(&p).is_ok_and(|q| q.v6 == l.v6 && q.ip == l.ip && q.tcp == l.tcp)
            && l.declared_len(&p) == p.len()
            && payload > 0
            && payload <= self.gso_size
            && p[l.ip + 13] & (TCP_SYN | TCP_RST | TCP_URG) == 0
            && u32::from_be_bytes(p[l.ip + 4..l.ip + 8].try_into().expect("4")) == self.next_seq
            && self.packet_len() - l.ip_overhead() + payload <= MAX_IP
            && run_key(&p, &l) == self.key;
        if !joins {
            return Err(p);
        }
        let flags = p[l.ip + 13];
        self.frame[VNET_HDR_LEN + l.ip + 13] |= flags & (TCP_FIN | TCP_PSH);
        self.frame.extend_from_slice(&p[l.hdr()..]);
        self.next_seq = self.next_seq.wrapping_add(payload as u32);
        self.count += 1;
        self.closed = payload < self.gso_size || flags & (TCP_FIN | TCP_PSH) != 0;
        Ok(())
    }

    /// The finished frame: GSO when segments joined, the packet as it was when none did.
    fn finish(mut self) -> Vec<u8> {
        if self.count == 1 {
            return self.frame;
        }
        let l = self.layout;
        let packet = &mut self.frame[VNET_HDR_LEN..];
        let len = packet.len();
        l.fix_ip(packet);
        let pseudo = l.pseudo(packet, len - l.ip);
        let at = l.ip + TCP_CSUM;
        packet[at..at + 2].copy_from_slice(&pseudo.to_be_bytes());
        let hdr = VnetHdr {
            flags: F_NEEDS_CSUM,
            gso_type: if l.v6 { GSO_TCPV6 } else { GSO_TCPV4 },
            hdr_len: l.hdr() as u16,
            gso_size: self.gso_size as u16,
            csum_start: l.ip as u16,
            csum_offset: TCP_CSUM as u16,
        };
        self.frame[..VNET_HDR_LEN].copy_from_slice(&hdr.encode());
        self.frame
    }
}

/// Frames for `packets`, each its own frame with an empty header: no merging.
pub(crate) fn unmerged(packets: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    packets
        .into_iter()
        .map(|p| {
            let mut frame = vec![0; VNET_HDR_LEN];
            frame.extend_from_slice(&p);
            frame
        })
        .collect()
}

/// Frames for `packets`, in order: each run of one flow's contiguous TCP data segments
/// becomes one GSO frame, and every other packet a frame of its own with an empty header.
pub(crate) fn coalesce(packets: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    let mut run: Option<Run> = None;
    for mut p in packets {
        if let Some(r) = run.as_mut() {
            match r.push(p) {
                Ok(()) => continue,
                Err(back) => p = back,
            }
        }
        frames.extend(run.take().map(Run::finish));
        match Run::start(p) {
            Ok(r) => run = Some(r),
            Err(p) => frames.extend(unmerged(vec![p])),
        }
    }
    frames.extend(run.map(Run::finish));
    frames
}

#[cfg(test)]
pub(crate) mod tests {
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
    pub(crate) fn tcp4(seq: u32, flags: u8, payload: &[u8]) -> Vec<u8> {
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

    pub(crate) const ACK: u8 = 0x10;
    pub(crate) const PSH: u8 = 0x08;
    const FIN: u8 = 0x01;

    pub(crate) fn data(len: usize, seed: u8) -> Vec<u8> {
        (0..len).map(|i| seed.wrapping_add(i as u8)).collect()
    }

    pub(crate) fn frame(hdr: VnetHdr, packet: &[u8]) -> Vec<u8> {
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
        assert_eq!(
            split_frame(&frame(hdr, &packet)),
            Err(FrameError::Truncated)
        );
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
        let p = vec![tcp4(0, ACK, &data(500, 0)), tcp4(500, ACK, &data(1000, 1))];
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
