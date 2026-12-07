//! The VPN packet channel's pump (decision 0007 §2.2), the same at both ends: frames from
//! the peer are split into packets and handed on, and packets for the peer are framed and
//! written, until the peer ends the channel or sends a malformed frame.

use chisel_core::vpn::{FrameError, FrameReader, MIN_PACKET, encode_frame};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

/// What one packet channel carried.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    /// Packets from the peer that `deliver` took.
    pub from_peer: u64,
    /// Packets written to the peer.
    pub to_peer: u64,
    /// Packets dropped either way: refused by `deliver`, or outside 20..=MTU.
    pub dropped: u64,
}

/// Pump `stream` until the peer ends it: each packet from the peer goes to `deliver`, which
/// says whether it took it (it must never wait, 0007 §5), and each packet from `outgoing`
/// is framed to the peer. When `outgoing` closes, the channel stays open for the peer. A
/// malformed frame ends it with the [`FrameError`].
pub async fn pump<S>(
    stream: S,
    mtu: usize,
    outgoing: &mut mpsc::Receiver<Vec<u8>>,
    deliver: impl FnMut(Vec<u8>) -> bool,
) -> (Counts, Option<FrameError>)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut counts = Counts::default();
    let error = pump_counting(stream, mtu, outgoing, deliver, &mut counts).await;
    (counts, error)
}

/// [`pump`], adding to the caller's `counts` as it goes, so that a caller whose future is
/// dropped mid-pump (a session that ended) still has what the channel carried.
pub async fn pump_counting<S>(
    stream: S,
    mtu: usize,
    outgoing: &mut mpsc::Receiver<Vec<u8>>,
    mut deliver: impl FnMut(Vec<u8>) -> bool,
    counts: &mut Counts,
) -> Option<FrameError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (mut from_peer, mut to_peer) = tokio::io::split(stream);
    let mut frames = FrameReader::new(mtu);
    let (mut buf, mut out) = (vec![0u8; 16 * 1024], Vec::new());
    let mut outgoing_open = true;
    let error = 'serve: loop {
        tokio::select! {
            read = from_peer.read(&mut buf) => {
                let n = match read {
                    Ok(0) | Err(_) => break None,
                    Ok(n) => n,
                };
                frames.push(&buf[..n]);
                loop {
                    match frames.next_packet() {
                        Ok(Some(packet)) => {
                            if deliver(packet) {
                                counts.from_peer += 1;
                            } else {
                                counts.dropped += 1;
                            }
                        }
                        Ok(None) => break,
                        Err(e) => break 'serve Some(e),
                    }
                }
            }
            packet = outgoing.recv(), if outgoing_open => match packet {
                None => outgoing_open = false,
                Some(p) if !(MIN_PACKET..=mtu).contains(&p.len()) => counts.dropped += 1,
                Some(p) => {
                    out.clear();
                    encode_frame(&p, &mut out);
                    if to_peer.write_all(&out).await.is_err() {
                        break None;
                    }
                    counts.to_peer += 1;
                }
            },
        }
    };
    let _ = to_peer.shutdown().await;
    error
}
