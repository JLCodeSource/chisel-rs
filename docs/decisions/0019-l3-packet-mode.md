# 0019: An L3 packet mode for the TUN VPN over QUIC datagrams (v0.5)

Status: proposed (bead crs-glf7, label design; WORK IN PROGRESS, an outline of the design, not yet the full
record). Design only. It absorbs crs-080x. It builds on [0007](0007-vpn-mode.md) (today's stream mode),
[0008](0008-quic-data-path.md) (QUIC, keys via the SSH session), [0017](0017-role-symmetry.md) and
[0018](0018-direct-paths.md) (datagram lanes, §7).

## Context

The real TUN VPN terminates every TCP connection in a userspace stack (smoltcp) and carries it as an SSH
stream (0007 §1). On a fast link that is the limit: the Bench-VPN run for v0.4.1 has TUN download at
1.3 Gbit/s on `lan`, against WireGuard 4.2 and Tailscale (kernel) 6.4. The remedy is the one WireGuard
uses: carry raw IP packets end to end, so both kernels run TCP and no userspace TCP stack is needed.

## Outline of the decision (to be written out)

1. **Transport.** QUIC datagrams, a dedicated packet lane registered over the attach stream (0008 §5, 0018
   §7). Keys come from the SSH session as in 0008 §4; `--require-pq` restricts QUIC's TLS to the hybrid
   groups, and without a PQ-capable QUIC handshake there is no L3 session. Datagram budget
   (`max_datagram_size`, about 1150 at the QUIC minimum, about 1400 at quinn's default ceiling) sets the
   inner MTU: the TUN MTU is taken from the budget after PMTU discovery, never below 1280; a packet over the
   current budget is dropped and answered with ICMP / ICMPv6 "too big" locally; inner packets are never
   fragmented across datagrams.
2. **Websocket-only path.** Packets over a stream are TCP-over-TCP. Recommendation: fall back to 0007's
   stream mode and log it once; `--vpn-l3=strict` fails instead of falling back. No L3 over a stream.
3. **Server side.** One TUN for the pool (all sessions), demultiplexed by destination address to the
   session's lane (a cryptokey-routing style table), opened through the privileged `tun-helper`. Routing is
   the operator's by default (forwarding, masquerade); an opt-in helper-managed NAT command is bounded to
   TUNs and prefixes the helper was allowed. Session-to-session packets switch in process.
4. **Addresses, offers, overlap.** The 0007 §3 pool and per-identity addresses are reused. Offers (0013) are
   routed to the offering session by longest prefix; a translated offer (0013 §17) is a stateless 1:1
   prefix rewrite on the offering node in both directions (NETMAP; NPTv6 for IPv6), with the ICMP inner
   header rewritten too. Overlapping real LANs stay possible because consumers only see virtual ranges.
5. **Coexistence.** Off by default, `--extended` only. A `vpn-l3` capability, `Mode` in `vpn-setup@D`, a
   per-identity `vpn.l3` opt-in; one mode per session; Go peers never see it.
6. **Symmetry (0017) and direct paths (0018).** Both ends run the same packet engine; either role may be
   the egress. Over a direct path the same lane rule applies, except that L3 packets never take the SSH
   lane (that would be TCP-over-TCP): lane loss drops packets and fails closed.
7. **MTU, ICMP, IPv6 first, GSO/GRO.** IPv6 first (no NAT needed, routed prefix); IPv4 follows with
   masquerade. TUN reads and writes in large segments (crs-obsp) are split to the datagram budget and
   coalesced on receive; multi-queue means several QUIC connections steered by flow hash.
8. **Threat model.** A peer can now inject arbitrary IP packets into the server's kernel. Per-packet:
   source address must be the session's own (or its offered prefixes); header validation (version, IHL,
   length, bounded extension headers, no source routing); fragments dropped and counted; protocol filter
   (TCP, UDP, ICMP echo and errors by default); destination checked against `allow` with the server's own
   addresses excluded; replies only to inbound traffic unless a `reach` rule says otherwise (userspace
   flow table).
9. **Benchmark plan.** Bench-VPN `lan`, `wan`, `lossy` with a new `chisel-rs l3` contender; targets: at
   least 2x the stream mode first, then WireGuard (kernel) on `lan`; no collapse on `lossy`.
10. **Slices** and **open questions for the maintainer**, each with a recommended answer: to be written.

## What is left to do

Write sections 1 to 9 in full, the numbered open questions with recommendations, the implementation order
(slices as beads), a threat-model entry (§4.15), the decisions index row, then run the docs checks.
