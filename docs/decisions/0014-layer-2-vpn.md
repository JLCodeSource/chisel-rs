# 0014: An optional layer-2 (Ethernet) VPN mode

Status: accepted, for a separate repository (bead crs-1sln, label vpn, v0.4; the maintainer's decisions
are in §12). **Layer 2 lives out of tree, in `chisel-rs-l2`**, built on a chisel-rs extension API
(bead crs-3kjg: an out-of-tree extension registers its own capability, setup request and channel, with
the identity and policy evaluator). **The core never contains bridging code.** The reason is the attack
surface: frame bridging puts the server on a LAN segment (§7, threat-model 4.8), and keeping that code
and its privilege outside the core means a build, a deployment or a vulnerability of the core never
includes it unless the operator chose the extension. No implementation until the extension API exists
and `chisel-rs-l2`'s beads are cut. The maintainer asked for it as
**one option among several, never the default, with the trade-offs logged**; §1 and §7 are written
to that.

**Amended after the maintainer's review (bead crs-o4mp):** even where the TAP pool exists on the
box, only authorised users may ever reach the LAN through it. §11 is that requirement and is
**decided** (the maintainer's), apart from the optional items it marks; it adds checks to §3, §4 and
§9 and settles parts of questions 3 and 4 of §10. §12 records the later decisions on every open question.
Wherever "the server" or `--vpn-l2` appears below, read it as the `chisel-rs-l2` extension loaded by
the server; the flags and the policy file keep their names.

Builds on [0005](0005-extension-mode.md) (`--extended`, capabilities, `name@domain` wire names),
[0006](0006-client-key-identity.md) (key identities), [0007](0007-vpn-mode.md) (the forward VPN: flows
rather than packets, the platform adapter, the TUN helper, per-identity `vpn` policy) and
[0013](0013-reverse-vpn.md) (a client offers a network; the policy grammar). It deliberately breaks
two of 0007's premises, no raw packets through the server and no privilege on the server, for the one
case that needs it (§1, §7). Protocol sections (§) refer to [protocol.md](../protocol.md); `@D` is the
runtime `--extension-domain` (0005 §4) and is never written into code or docs as a literal.

## Context

The VPN of 0007 is layer 3 by construction. A client's TCP and UDP are terminated locally and
carried as flows; the server dials out with ordinary sockets. The client's address comes from a
server-side pool and is only a label (0007 §3). So **ARP, DHCP, mDNS, NetBIOS and every other
broadcast never cross it**, and a client cannot be "on" a remote LAN: it cannot take the LAN's
DHCP lease, be reached by name or by broadcast, run a protocol that is not TCP, UDP or ICMP, or
bring up a device that expects Ethernet.

`ssh -o Tunnel=ethernet` (OpenSSH's `tun@openssh.com` with mode 2) is the model the maintainer
points at: a TAP on one end carries Ethernet frames over the session and the other end bridges them
onto a real LAN, so the joining side gets the LAN's own DHCP lease and sits on its broadcast domain.

That is a different security and performance object from everything chisel-rs has so far, and the
record says so up front:

| | userspace mode (0007) | TUN adapter, L3 (0007 §8) | layer-2 mode (this record) |
|---|---|---|---|
| What the client has | local SOCKS5 or HTTP proxy, or `vpn_connect` | a TUN with a pool address | a TAP, a MAC, and whatever the LAN gives (DHCP) |
| What crosses the wire | flows (`vpn-tcp@D`, `vpn-udp@D`) | flows, from a userspace stack on the device | **raw Ethernet frames** |
| What the server does | dials out with sockets | dials out with sockets | **bridges frames onto a LAN** |
| Server privilege | none | none | admin-made TAPs and a bridge (§3) |
| TCP inside TCP | never | never | **yes, for inner TCP** (§7) |
| Policy granularity | CIDR, port, protocol per flow | the same | **the whole segment**, minus a few frame filters (§4) |
| Windows | yes (userspace) | Wintun, through a helper | TAP-Windows only (§8) |
| Default | n/a | n/a | **off; opt in on both sides, per identity** |

## Decision

### 1. Principles

1. **Never the default.** The server needs `--vpn-l2` (it needs `--extended --vpn` already); the
   identity needs an `l2` entry in its `vpn` policy; the client needs `--vpn-l2-tap`. Any one
   missing means no L2, and the plain and L3 VPN paths are untouched. Password users never get L2,
   as for the VPN (0006 §8).
2. **Linux first, on both ends.** A TAP can be had unprivileged only on Linux (an admin-made, user
   owned device, as for TUN today, 0007 §8). Other platforms are §8's open questions, not promises.
3. **One mode per session in v1.** A session is userspace/TUN L3 *or* L2, chosen by the client's
   setup request. Both sit beside each other, in the same binary and the same identities file,
   but a session does not carry both: policy and accounting stay simple (§9).
4. **The L2 server is a bridge port, not a router.** chisel does no routing, NAT or DHCP here. The
   LAN does what a LAN does; the tunnel is a long cable.
5. **First-hop safety is on by default.** The cheap frame checks of §4 (source MAC, ethertype,
   DHCP-server, router-advertisement and BPDU guards) run in chisel whatever the host's bridge
   configuration, so the mode is not safe only if an admin remembered a firewall rule.

### 2. Wire

A new capability, **`vpn-l2`** version 1, offered as `{"vpn-l2":[1]}` in
`ChiselRsExtensions.Offer` and agreed by an `--extended` server only when started with `--vpn-l2`
(0005 §2, §4). A separate capability, not a field of `vpn`: 0005 forbids changing what an existing
message means, and a Go or older peer must see nothing change. Every name below is refused (channel
open failure, request failure) unless `vpn-l2` was agreed.

**Not `tun@openssh.com`**, for the reasons of 0007 §2: its meaning is "open a numbered device on the
peer", which is the privileged model; chisel's SSH runs inside a WebSocket, so no OpenSSH peer ever
speaks to it; and reuse would promise those semantics. We take the framing idea and use our own names.

#### 2.1 Setup: the `vpn-l2-setup@D` global request

Sent once by the client after `config`, with `want_reply`. JSON (fields can be added in v1):

- Request: `{"Mtu":1500,"Mac":"02:..."}`. `Mtu` is the client TAP's MTU; `Mac` is optional and
  only a wish (§4).
- Success reply: `{"Mac":"02:ab:..","Macs":1,"Mtu":1500,"Bridge":"br-lan"}`: the source MAC the
  session may use, how many it may use (§4), the frame MTU granted, and the bridge's name for logs
  only (not a handle: the client cannot choose it).
- Failure reply: a reason string (`l2 not allowed for this user`, `no free tap`), logged by the
  client and turned into a VPN error. Plain remotes keep working (0005 §3).

#### 2.2 Frame channel: `vpn-frames@D`

One per session, opened by the client after setup, no extra data. Channel data is a stream of
frames in both directions, framed like 0007 §2.2:

```text
uint32  length N (big-endian, 14 <= N <= Mtu + 14)
byte[N] one Ethernet II frame: destination MAC, source MAC, ethertype, payload. No FCS.
```

- A frame may span SSH data messages and a message may carry several. A length outside the range
  closes the channel (a framing error is a bug, not loss). A frame the filters of §4 refuse is
  dropped and counted, not a channel error.
- **No 802.1Q tag in v1**: a tagged frame is a filtered frame (§4). VLANs are the bridge's business (§4).
- **No fragmentation, anywhere.** The carrier is a byte stream, so unlike 0007 §6 there is no
  wire MTU below the LAN's: the granted `Mtu` is the LAN's (1500 by default, at most the TAP's and
  the bridge's own), so DHCP-less IPv6 and PMTUD behave as on the LAN. A frame larger than `Mtu + 14`
  is dropped. Frames are never split or merged; ordering is the channel's.
- Backpressure: a bounded queue per session each way with tail drop for frames, so one slow client
  cannot grow the server's memory; a frame dropped for the queue is counted separately (§7).

#### 2.3 Session wiring

The client opens nothing L2 unless `vpn-l2` was agreed **and** `vpn-l2-setup@D` succeeded. Against a
Go server, or a chisel-rs server without `--extended --vpn --vpn-l2`, it fails with
`server did not negotiate the vpn-l2 extension (...)` and plain remotes still run. A client that
sends both `vpn-setup@D` and `vpn-l2-setup@D` gets a refusal for the second (principle 3).

### 3. Who bridges, and with what privilege

**The server bridges** in v1: each L2 session is attached to a TAP on the server that is a port of a
bridge the admin made. The offering-client variant (0013's direction: a client bridges its own LAN
to the server's side) uses the same wire with the roles of channel opener and bridge swapped; it is
deferred (§10, question 2) because the single direction already needs every control in this record.

| Piece | Who | Privilege |
|---|---|---|
| The bridge (`ip link add br-lan type bridge`, the LAN NIC and its addresses) | the admin, once | root, before chisel starts |
| A pool of user-owned TAPs (`ip tuntap add dev chisel-l2-0 mode tap user chisel`) | the admin, once | root, before chisel starts |
| TAPs put into the bridge (`ip link set chisel-l2-0 master br-lan`) | the admin, once | root |
| Attaching a TAP (`TUNSETIFF` with `IFF_TAP | IFF_NO_PI`), reading and writing frames | the chisel server | **none**: the same unprivileged attach as `Tun::open` today (0007 §8) |

**Recommendation: no new privilege in chisel for v1.** The server takes `--vpn-l2-taps
chisel-l2-0,chisel-l2-1,...`; a session claims a free one for its life and releases it on close;
no free TAP is `no free tap`. The pool size is the session limit. The admin owns the bridge,
its VLAN filtering, its STP and its firewall.

**The helper option.** `crates/tun-helper` (the CAP_NET_ADMIN helper of crs-10g.4, `docs/vpn-helper.md`)
could grow two commands next to `open-tun`/`addr`/`route-add`/`close`, so no admin step per TAP is
needed:

```text
open-tap <name> <mtu>          create the TAP <name> (no address), up; the reply carries its fd
bridge-add <name> <bridge>     put the TAP into <bridge>; refused unless <bridge> is on the helper's allowlist
```

with `close` also removing the TAP from its bridge. The rules, if it is ever built: the helper
**never creates or removes a bridge** and never touches an interface it did not create; `<bridge>` must
be named in the helper's own configuration (an admin-written file, not an argument chisel can
choose), so a compromised chisel cannot bridge a TAP onto an arbitrary interface; the TAP gets no
address and `IFF_TAP` frames are never routed by the helper. The helper stays the only holder of
CAP_NET_ADMIN, as for TUN. **Not recommended for v1**: it moves the bridge membership decision into
a running process, which the pre-made pool does not; add it only if the pool is too static in practice.

`macvtap` (one MAC per instance, frames to a single process, no bridge, the LAN NIC is the parent)
is the alternative to a bridge and needs the same admin step. It cannot carry more than the MAC the
kernel gave it, so a client with VMs behind it (`Macs > 1`) is impossible, and the host cannot talk
to its own macvtap in some modes. **Bridge first; macvtap noted, not designed.**

### 4. Policy: what can still be filtered at L2

The L3 `vpn.allow` list of 0007 §7 (CIDR, port, protocol) does **not** apply as it stands: the server
no longer sees flows. The client can send any IP packet to any host on the segment. What replaces it
is an `l2` entry in the identity's `vpn` object (absent means no L2), in 0013 §10's strict grammar (an
unknown field fails the load, the last good file is kept):

```json
"vpn": {
  "l2": {
    "macs": 1,
    "mac": "02:00:5e:00:00:07",
    "ethertypes": ["0x0800", "0x0806", "0x86dd"],
    "max-broadcast-pps": 100,
    "max-pps": 20000
  }
}
```

Enforced by chisel on every frame, in both directions, whatever the bridge does:

| Check | Direction | Default | Why |
|---|---|---|---|
| Source MAC is the session's (`macs`, default 1; assigned, or `mac` in policy) | client to LAN | on | the bridge learns MACs from frames: a client using another host's MAC would capture its traffic (MAC spoofing / CAM poisoning). The assigned MAC is a locally administered one derived from the identity name, like the addresses of 0007 §3, so it is stable across reconnects. A client's `Mac` wish is honoured only if policy allows it and nobody else holds it |
| Ethertype allowlist | both | IPv4, ARP, IPv6 | everything else (LLDP, LACP, STP/BPDU `01:80:c2:..`, vendor protocols, 802.1Q, PTP) is dropped. Anything wider is named in policy |
| DHCP server guard | client to LAN | on | a DHCPv4 reply (UDP 67 to 68) or DHCPv6 advertise from the client is dropped, so a client cannot be a rogue DHCP server on the LAN |
| Router-advertisement guard | client to LAN | on | ICMPv6 router advertisements (type 134) and redirects from the client are dropped, for the same reason |
| ARP sanity | client to LAN | on | the ARP sender hardware address must be the session's MAC, so a client cannot poison others' caches for a third MAC; the sender IP is not checked (the client may use any address the LAN gives it, a static one included) |
| Broadcast and multicast budget | LAN to client | `max-broadcast-pps` | a LAN's mDNS, SSDP and NetBIOS chatter would otherwise be the tunnel's load (§7); over budget is dropped and counted |
| Frames per second | both | `max-pps` | a flood from the client cannot saturate the LAN or the server |

What the grammar can **not** do, and the record logs as a consequence rather than hides: filter by
destination host, port or protocol; tell a DNS query from an SSH login; or stop a client from
scanning, ARP-probing, or attacking every host on the segment. If a deployment needs that, it
needs the L3 VPN with `vpn.allow`. A "parse IPv4/IPv6 headers and apply `allow` per frame" mode is
possible; **decided in part (§12, question 7):** an optional, **stateless** L3/L4 filter on frames is
in, reusing the shared allow/deny evaluator (0013 §10); stateful filtering stays with the host's `nft`
bridge family.

**VLANs** are the bridge's job: the TAP is an access port with a PVID (`bridge vlan add dev
chisel-l2-0 vid 20 pvid untagged`) on a VLAN-filtering bridge, so the client sees one VLAN and cannot
tag. Selecting a VLAN per identity then means one TAP pool per VLAN (`--vpn-l2-taps` accepts a
`name:group` form, and the identity names a group): decided in §10, question 5.

**Reload.** An identities-file reload applies to new frames and, where the new policy refuses the
session (no `l2` entry, fewer `macs`), closes the session, as 0007 §7 does for flows.

#### 4.1 Strict by default, and the optional frame filter (decided, §12)

- **Strict mode is on by default** (reverses the original recommendation of §10, question 6): in
  both directions only **unicast, ARP, DHCP (v4 and v6) and IPv6 neighbour discovery** pass. Multicast
  and broadcast beyond those, so **mDNS, SSDP and NetBIOS, are dropped** unless the identity opts in
  per protocol: `"discovery": ["mdns","ssdp","netbios"]`. The broadcast budget of §4's table still
  applies to what is let in.
- **Optional frame filter.** An `l2` entry may carry `"allow"` and `"deny"` lists in 0013 §10's grammar
  (CIDRs, protocol, ports), evaluated by the shared evaluator on the IP header and the TCP or UDP port
  of each frame, **statelessly**: per frame, no connection tracking, no reassembly (non-first
  fragments are judged on their IP header alone and dropped when ports are listed). Absent lists mean
  no filter (the whole segment, as in §4's table). It is a guard rail, not a firewall: a stateful policy
  (return traffic only, rate by connection) is the host's `nft` bridge family.

#### 4.2 Worked examples

All are `l2` entries of one identity's `vpn` object; "passes" is what the TAP carries in either
direction. Everything not listed as passing is dropped and counted by reason (§7, item 9).

1. **Join the LAN like a laptop.**
   ```json
   "l2": { "macs": 1 }
   ```
   *Passes:* unicast IPv4, IPv6 and ARP to and from the LAN, DHCP and ND, within the default
   `max-pps` and broadcast budget. *Dropped:* mDNS, SSDP, NetBIOS (strict), other ethertypes (STP,
   LLDP, 802.1Q), frames whose source MAC is not the session's, DHCP server replies and router
   advertisements from the client.
2. **A guest or IoT VLAN through a TAP group.**
   ```json
   "l2": { "group": "guest", "macs": 1, "max-pps": 5000 }
   ```
   with `--vpn-l2-taps chisel-l2-0:lab,chisel-l2-1:guest` (§10, question 5). *Passes:* as example 1,
   on a TAP whose bridge port has the guest PVID. *Dropped:* as example 1; the client can neither see
   the lab VLAN nor tag a frame onto it (tagged frames are dropped). No free `guest` TAP is `no free
   tap`, never a fall-through to `lab`.
3. **VMs behind the client.**
   ```json
   "l2": { "macs": 4 }
   ```
   *Passes:* frames from up to four source MACs (the session's own and three learned, first come), so
   the VMs' NICs appear on the LAN. *Dropped:* a fifth MAC; a MAC another session holds; the rest as
   example 1. The ARP sender check allows any of the four.
4. **Discovery opted in.**
   ```json
   "l2": { "macs": 1, "discovery": ["mdns", "ssdp"] }
   ```
   *Passes:* example 1, plus mDNS (UDP 5353 to `224.0.0.251` and `ff02::fb`) and SSDP (UDP 1900 to
   `239.255.255.250`), inside the broadcast budget. *Dropped:* NetBIOS (not listed) and the rest of
   example 1.
5. **Locked down, IPv4 only, with a rate cap.**
   ```json
   "l2": {
     "macs": 1,
     "ethertypes": ["0x0800", "0x0806"],
     "allow": ["10.20.0.0/24:tcp/22,443", "udp/53"],
     "max-pps": 2000,
     "max-broadcast-pps": 20
   }
   ```
   *Passes:* ARP, DHCPv4, IPv4 to `10.20.0.0/24` on TCP 22 and 443 and UDP 53 (anywhere), up to 2000
   frames a second. *Dropped:* all IPv6 (so ND too), every other IPv4 destination and port, ICMP (not
   listed), and anything over the caps. Stateless: a reply is judged by the same list on its own
   ports, so a server answering from a port outside the list is dropped.

An audit line for a refused frame (rate-limited per session and reason; the first of each reason per
minute is always written, §11.3):

```text
l2 drop identity=lab-laptop key=SHA256:9uQ... tap=chisel-l2-0 mac=02:00:5e:00:00:07 peer=203.0.113.9 dir=to-lan reason=filter-deny frame=ipv4 src=10.20.0.7 dst=10.20.5.9 proto=tcp dport=3389 count=14 since=10:42:01
```

Fields are never frame payload: only the reason, the header facts the decision used, and the count since
the last line.

### 5. The client

The client side is the TUN adapter's twin: **it only obtains a device and runs frames**; the OS does
the rest.

- `--vpn-l2-tap NAME` attaches an admin-made, user-owned TAP (`TUNSETIFF`, `IFF_TAP | IFF_NO_PI`),
  exactly like `--vpn-tun` (0007 §8), with no privilege. `--vpn-l2-tap-fd N` takes one passed down
  (the `--vpn-tun-fd` of crs-a30v). The client sets the TAP's MAC to the granted one (it needs
  `CAP_NET_ADMIN` for `SIOCSIFHWADDR`, so an admin-made TAP is created with the MAC already, `ip link
  set dev NAME address ...`; or the helper's `addr`-like command, §3). If the TAP's MAC is not the
  granted one, the client says so and stops: its frames would all be dropped.
- chisel runs **no DHCP client** and sets no address, route or DNS: the OS's own (`dhclient`,
  `systemd-networkd`, NetworkManager) does, on the TAP, as it would on any NIC. That is the point of
  the mode and the reason the client side stays small.
- The client refuses a TAP that is a bridge port or has an address on a network it is also connected
  to, as far as it can tell (§7, loops).
- The same reconnect rules as the VPN: the TAP and its MAC are kept across a reconnect; a new session
  claims a TAP again.

### 6. Beside the L3 VPN and userspace mode

- **Same extension machinery and policy file.** `vpn` and `vpn-l2` are two capabilities; `--vpn` and
  `--vpn-l2` are two server flags; an identity's `vpn` object has `allow` (L3) or `l2` (this), not
  both in v1 (principle 3). A server may run both modes for different identities.
- **Userspace stays the universal fallback** and the recommended mode for "reach these hosts".
  **Routed access covers most needs** without a bridge: the L3 VPN's hub routing between clients
  (0013 §6), names of offered networks resolved on the offering client (crs-8q30), and an optional
  mDNS/SSDP discovery relay between an offered LAN and VPN clients, without layer 2 (crs-pn4y). **L2 is
  for what remains:** a DHCP address from the LAN, non-IP protocols, Wake-on-LAN, and a device or VM that
  must appear on the LAN with its own MAC.
- **The reverse VPN (0013) and L2** are separate. 0013 makes a client's LAN reachable by flows;
  an L2 offer would bridge a client's LAN to the server. It is a later bead if wanted (§10, question 2).
- **QUIC and MASQUE** ([0008](0008-quic-data-path.md), [0009](0009-masque.md)): a datagram-capable
  data path would remove the TCP-in-TCP cost of §7 for L2 frames (CONNECT-ETHERNET does not exist in
  MASQUE today; CONNECT-IP is L3). The frame channel is the ordered fallback; a datagram variant
  can be added under the same capability version bump.

### 7. Trade-offs logged

Each is a cost the maintainer accepts by turning the mode on. They go into `docs/vpn-bench.md`'s
"not covered" notes and the CLI help when the mode is built.

1. **The client joins the LAN's trust domain.** Every host on the segment can talk to the client and
   the client to them, and the client sees the LAN's broadcasts, ARP, mDNS and DHCP. A compromised
   client or a hostile user with a key is a host on the LAN: lateral movement is not filtered (§4).
   The server's operator must give L2 to identities they would give a cable to.
2. **ARP and DHCP exposure, both ways.** A rogue DHCP server, router advertisement, or ARP poisoning
   from the client are blocked by the default guards (§4); the reverse, a hostile LAN host
   attacking the client, is the usual LAN risk and is the client's firewall's problem.
3. **Loops.** The tunnel is a bridge port. If the client bridges its TAP with a NIC on the same LAN,
   or a second session of the same LAN is bridged on the client, frames circle and a broadcast storm
   follows. STP does not help: BPDUs are dropped (§4). Controls: the source-MAC check drops a looped
   frame (its source is not the session's MAC); the budgets of §4 bound the storm; the bridge can use
   `bpdu_guard`/port isolation; the client refuses a bridged TAP (§5). Residual: a misconfigured
   admin bridge. Documented, not solved.
4. **Broadcast load over the tunnel.** A busy LAN delivers its broadcast and multicast to every
   port, so each client costs the LAN's chatter in bandwidth over a link that is much slower than
   the LAN. The budget drops the excess (and counts it) rather than melting the carrier; 
   strict mode (on by default, §4.1) passes only unicast, ARP, DHCP and ND.
5. **TCP-in-TCP.** Inner TCP rides an outer TCP carrier: two retransmission loops stacked, and the
   collapse under loss that 0007 §1 gave as the reason for flows. The L2 mode accepts it, as OpenVPN
   over TCP and `ssh -w` do; the Bench-VPN `lossy` rows show the size of it. Use the L3 modes for
   bulk traffic, L2 for what needs L2.
6. **No per-flow policy** (§4). The single biggest loss against the L3 VPN's model; it is what a
   LAN is.
7. **The server is a privileged-adjacent component.** Bridge membership is a network-layer
   decision. In v1 the admin makes it before chisel runs (§3); a helper would move it into a
   process (not recommended for v1).
8. **MAC address space and the bridge's table.** One session per TAP, `macs` per session, so the
   forwarding table is bounded by the pool size times `macs`, not by what clients send.
9. **Observability.** Per-session frame counters (in, out, dropped by reason: source MAC, ethertype,
   DHCP server, RA, ARP, broadcast budget, rate, queue) are in `stats` and rate-limited logs
   (0013 §12), since a dropped frame is otherwise invisible.
10. **Maintenance.** A second frame channel, a second policy block and a TAP pool are code and docs
    to keep true; the mode earns that only if it is used. Hence behind its own flag, off by default.

### 8. Platforms

| Platform | Client | Server | Notes |
|---|---|---|---|
| Linux | yes (user-owned TAP) | yes (TAP pool + bridge) | the design target |
| macOS | not in v1 | no | `utun` is L3 only. A Layer-2 device exists as `feth` (a pair of fake Ethernet interfaces, usable with `bridge`), but it needs root to create and is not user-attachable; a later bead if wanted. **Unverified:** nothing here has been tried on macOS |
| Windows | not in v1 | no | **Wintun is L3 only** (0007 §8), so it cannot carry frames. L2 needs TAP-Windows (the `tap-windows6` NDIS driver OpenVPN ships): a signed kernel driver, an admin install, a different device API (overlapped `ReadFile`/`WriteFile` on a device path, `TAP_IOCTL_*`). A separate adapter bead behind the same `FrameDevice` seam, after Linux works |
| Android, iOS | no | no | `VpnService` and Network Extension are L3 packet APIs |

The seam mirrors 0007 §8's `PacketDevice`: a `FrameDevice` (one Ethernet frame in, one out, MTU) with
a Linux TAP implementation and a test double (a datagram socket pair, as `packets_are_pumped_both_ways`
uses for TUN). Nothing in the engine depends on the platform.

### 9. The test plan

Written first, as for 0007 §10 and 0013 §13; each is a unit, fixture-driven or conformance-style test,
and the real-device ones run in the `real TUN (Linux)` job's twin (a CI job that creates a bridge and
two TAPs as root, then runs the tests unprivileged):

- Wire: the length-prefix frame round trip, a length outside `14..=Mtu+14` closes the channel, a
  frame spanning messages, several frames in one message, refusal of `vpn-frames@D` before agreement,
  Go-server and no-`--vpn-l2` rows refuse with the named error.
- Policy: strict grammar (unknown field, bad MAC, bad ethertype each fail the load, last good kept);
  absent `l2` means no L2; password users refused; reload closes a session whose entry went.
- Filters, each with a frame that must pass and one that must not: source MAC (own, other, broadcast
  as source), ethertype allowlist (STP, 802.1Q, LLDP dropped), DHCPv4 and DHCPv6 server messages,
  router advertisement, ARP sender hardware address, broadcast budget (a burst over the budget is
  dropped and counted), rate, queue tail drop.
- Pool: claim, release on close, `no free tap`, two sessions never share a TAP.
- Real devices (privileged job): two TAPs on a bridge, a frame in one is received on the other and
  on a veth stand-in for the LAN; a DHCP exchange against a `dnsmasq` on the veth gives the client
  TAP a lease, with no chisel code involved on the lease.
- Access control (§11): the tests listed in §11.5 are part of this plan and are written first.
- Docs: a test that every `vpn-l2` flag and the policy fields are in `docs/` (the existing docs
  tests extend; no new script is needed).

### 10. Open questions, with a recommendation each

The recommendations below are as first written; **§12 records the maintainer's decision on each**, and
where it differs (questions 6 and 7), §12 and §4.1 govern.

1. **A new capability or a mode of `vpn`?** *Recommendation:* new capability `vpn-l2` (§2). A
   mode field inside `vpn` would change what an agreed `vpn` means for old peers.
2. **Which side bridges first?** *Recommendation:* the server in v1; the reverse (a client offering
   its LAN as an L2 segment to the server) as a later bead sharing the wire, because the server-side
   needs of v1 (pool, filters, accounting) are all required by either direction.
3. **Privilege for TAP and bridge.** *Settled in part by §11 (crs-o4mp): the pool is
   admin-made, owned by the chisel service user only, and refused otherwise; the helper's TAP commands, if
   ever built, obey the same rule.* *Recommendation:* admin-made TAP pool and bridge, attached
   unprivileged (§3). Helper commands `open-tap` and `bridge-add` only if the static pool proves
   too limiting, with an allowlist of bridges the helper itself reads and never a bridge-creating
   command.
4. **MAC assignment.** *Settled in part by §11 (crs-o4mp): the session's MAC is pinned for the life of
   the TAP claim and audited.* *Recommendation:* server-assigned, derived from the identity name,
   locally administered, one per session (`macs: 1`); a client `Mac` wish honoured only if policy
   names that MAC. `macs > 1` (VMs behind a client) is allowed per identity but defaults to 1.
5. **VLANs.** *Recommendation:* no tags on the wire; the VLAN is the bridge port's PVID. For
   per-identity VLANs, group the TAP pool (`--vpn-l2-taps chisel-l2-0:lab,chisel-l2-1:guest`) and let
   the identity name a group, rather than teaching chisel 802.1Q.
6. **A `strict` mode** *(reversed, §12: on by default)* that passes only unicast, ARP, DHCP and ND (no mDNS/SSDP/NetBIOS
   multicast). *Recommendation:* off by default (the point of L2 is discovery to work) and
   offered as a per-identity option from the start; implementation bead after the base.
7. **Per-frame L3 allow.** *(Reversed in part, §12: an optional stateless filter is in.)* *Recommendation as first written:* no. It is a packet filter inside chisel; the L3 VPN
   exists for per-flow policy and the host's `nft` bridge family can filter at L2 for an admin who
   wants it.
8. **One mode per session.** *Recommendation:* yes in v1 (principle 3); revisit if a real
   deployment wants a LAN and flows from one client. The two modes can share a server and a
   client binary.
9. **Frame MTU.** *Recommendation:* the bridge's own (1500 by default, `Mtu + 14` in the framing, §2.2),
   not 0007's 1400: there is no fragmentation and no wire MTU to fit under.
10. **IPv6 and ND.** *Recommendation:* IPv6 is an allowed ethertype with the RA guard on;
    SLAAC and DHCPv6 are the LAN's business. The guards cover ICMPv6 type 134 (RA) and 137
    (redirect) from the client only.
11. **Naming.** *Recommendation:* server `--vpn-l2` and `--vpn-l2-taps`, client `--vpn-l2-tap` and
    `--vpn-l2-tap-fd`; capability `vpn-l2`; channel `vpn-frames@D`; request `vpn-l2-setup@D`.
12. **Platforms.** *Recommendation:* Linux only in v1; Windows via TAP-Windows and macOS via
    `feth` are separate adapter beads after Linux works, and may never ship.

### 11. Only authorised users reach the LAN (amendment, crs-o4mp)

The principle, decided by the maintainer: **having a TAP pool on the box must never be enough to reach
the LAN.** Layer 2 already needs three opt-ins (server `--vpn-l2`, an identity's `vpn.l2` entry, client
`--vpn-l2-tap`) and the first-hop frame guards of §4. This section closes the local and authentication
gaps around them. Each rule is a requirement on the implementation and has a test in §11.5.

#### 11.1 The TAP pool is the chisel service user's alone

- Every pool TAP is made **persistent** by the admin (§3) with `TUNSETOWNER` and `TUNSETGROUP` set to
  the chisel service user and group (`ip tuntap add dev chisel-l2-0 mode tap user chisel group chisel`),
  and is a port of **the one named bridge** and no other (§3). Nothing else is ever given the TAP.
- chisel **checks each TAP before it will use it, at start and at every claim,** and refuses, and logs
  the reason, when any of these holds:
  - its owner or group is not exactly the user and group chisel runs as (so another local user could
    attach with `TUNSETIFF`, or the TAP is one a different service made);
  - it is not persistent, or its flags are not `IFF_TAP | IFF_NO_PI` (`/sys/class/net/<tap>/tun_flags`,
    `owner`, `group`);
  - it is already open: `TUNSETIFF` returns `EBUSY` for an attached TAP, which chisel reports as
    "tap in use by another process", never as "try the next one silently";
  - it is a port of any master other than the configured bridge, or of none (`/sys/class/net/<tap>/master`).
  A pool entry that fails is **marked unusable** and the server logs it once at `error` level; if no
  entry is usable the server refuses to start with `--vpn-l2` (the same posture as a TUN that cannot
  open, 0007 §8). `chisel` never *fixes* an unsafe TAP: it has no privilege to, and a repair by the
  process that is being protected is the wrong direction.
- Pool device nodes and sysfs are the admin's: the record states the setup (owner, group, bridge) as the
  required one and `docs/vpn-l2.md` (with the implementation) carries it, with a `chisel vpn-l2 check`
  command that runs the same checks read-only and exits non-zero, so an admin can test a box before
  starting the server.
- **No local path into L2.** There is no `@local` consumer, local proxy or loopback listener for L2
  (0013 §5's server proxies are L3 and flow-based and never carry frames). The only way to put a frame
  on a pool TAP is a session of §11.2 holding it; the server never forwards between a TAP and any
  local socket, and the control socket (0011 §8) has no L2 operation. The helper's TAP commands, if ever
  built (§3), apply the same owner rule, take the bridge from the helper's own file and refuse a TAP the
  helper did not create.

#### 11.2 Who may hold an `l2` grant

- **Key identities only.** An `l2` entry on a password user, on the shared `--auth` user or in the
  authfile is a load error ("l2 needs a key identity"), not an ignored field (0006 §8); a session that
  authenticated by password is refused `vpn-l2` at negotiation with that reason.
- **Per-session proof of the grant.** `vpn-l2` is agreed only if the identity has an `l2` entry **and**
  the session's authenticated key is one of that identity's keys at the moment of the request (the
  policy lookup of 0006 §8, not a cached decision).
- **Optional, per identity or per server, additional requirements** (off by default, since each needs
  something outside this record to exist):
  - `"require-pq": true` (or server `--vpn-l2-require-pq`): refuse L2 unless the session negotiated the
    post-quantum hybrid key exchange (crs-nuc5). A recorded L2 session is the whole LAN's traffic, which
    is the case that most deserves it.
  - `"require-client-cert": true` (or server `--vpn-l2-require-client-cert`): refuse L2 unless the
    transport presented a verified mTLS client certificate (crs-d222). A refused session says which
    requirement was missing.
  When either is configured and unmet, the capability is left out of `Accept` with the reason (0005 §2).
- **Short-lived and revocable grants.** An `l2` entry may carry `"not-after": "<RFC 3339>"`; an expired
  entry grants nothing, and a session past it is closed. A grant with no `not-after` is allowed but
  logged at start as a warning. (The same expiry idea as 0015 §2's admin grants.)
- **Live revocation.** Removing the `l2` entry, removing or changing the key, or an expiry **closes the
  `vpn-frames@D` channel and the session at once**, before the next frame is forwarded: the frame pump
  re-checks a generation counter of the identity index on every frame (a relaxed atomic load, not a lock)
  and on a reload (0006 §5). The TAP is released only after the pump has stopped, so no frame is written
  after revocation.

#### 11.3 One TAP per session, never shared

- A session claims **one** TAP and holds it exclusively until it closes; two sessions, and two
  identities, never share a TAP, and a TAP is never reassigned while open. `no free tap` is the
  refusal when the pool is exhausted (§3).
- The session's **MAC is pinned** for the claim: it is the one of §4 (assigned from the identity name,
  or the one policy names), fixed before the first frame and unchangeable by the client. A client's
  frame with any other source MAC is dropped and counted (§4); a reconnect gets the same MAC.
- **Audit lines**, one per event, at `info`, with the fields `identity`, `key` (fingerprint), `tap`,
  `mac`, `peer` (the address the session came from), and for a close a `reason` and the counters:
  - `l2 attach`: a TAP was claimed and the session agreed `vpn-l2`;
  - `l2 detach`: the session closed, the TAP was released (reasons: client closed, revoked, expired,
    error, server stopping);
  - `l2 refused`: setup failed or was refused, with the **cause** (not a key identity, no `l2` entry,
    expired, missing pq, missing client cert, no free tap, tap failed its checks, mac in use). Refusals are
    rate-limited per peer so a flood cannot fill the log (0007 §7's pattern), and the first of each cause
    per minute is always written.
  These go through the audit writer of 0011 and never contain a key, a frame's payload or a password.

#### 11.4 What this settles

- **Question 3 (privilege)** in part: the TAP pool is admin-made and is hardened and verified by chisel
  (§11.1); the helper commands remain optional and are bound by the same rule.
- **Question 4 (MAC assignment)** in part: pinned for the claim, audited (§11.3).
- It adds to the **trade-offs** of §7: the pool can be *unusable* on a badly set up box, by design, and
  that is the failure mode wanted.
- It leaves open, and does not decide: whether `require-pq` or `require-client-cert` become **default on**
  for L2 (recommendation: off in v1, on in a later release once crs-nuc5 and crs-d222 have shipped), and a
  per-session byte quota.

#### 11.5 Tests the implementation carries

Written first, red before green, each named in the bead that builds it:

- **Pool hardening.** A pool TAP owned by a different user, or with a different group, is refused and
  logged; one that is already open (second `TUNSETIFF`) is refused as in use; one that is not persistent,
  has the wrong flags or is in a different bridge or none is refused; the server with no usable TAP does
  not start; a refusal's log line names the TAP and the cause. In the privileged job (§9), a **second
  local user cannot open a pool TAP** (`open(/dev/net/tun)` then `TUNSETIFF` for the name fails with
  `EPERM`/`EBUSY`), and `chisel vpn-l2 check` exits non-zero on each bad setup and zero on the good one.
- **No local path.** There is no listener, proxy or control-socket operation that reaches a TAP: a test
  enumerates the server's sockets with `--vpn-l2` and a pool and finds none that carry frames; a
  `@local` consumer cannot send a frame.
- **Who may hold a grant.** A password-authenticated session, the shared `--auth` user and an identity
  with no `l2` entry are each refused with the named reason, and `l2` on a password user fails the load
  with the last good file kept; an expired `not-after` grants nothing; `require-pq` and
  `require-client-cert` each refuse a session that lacks them and accept one that has them.
- **Live revocation.** With frames flowing, removing the `l2` entry, removing the key, or the expiry
  closes the channel and the session, and **no frame is written to the TAP after the revocation is
  observed** (a test that counts TAP writes across the reload); the TAP is released afterwards and
  reusable.
- **One TAP per session.** Two sessions never receive the same TAP; two identities never share one; a
  second session of the same identity gets a different TAP or `no free tap`; the session's MAC cannot be
  changed by the client and is the same after a reconnect.
- **Audit.** `l2 attach`, `l2 detach` and `l2 refused` are written with identity, key fingerprint, TAP,
  MAC and peer for each case above, none with a secret or frame content, and refusals are rate-limited.

### 12. The maintainer's decisions (review of 2026-12-07)

**Where it lives.** Accepted for a **separate repository**, `chisel-rs-l2`, on the extension API of
crs-3kjg. The core never contains bridging code, TAP handling or the `vpn-l2` wire: that keeps the
LAN-bridging attack surface and its privileged setup out of every build that did not ask for it. The core
supplies only the seams the extension needs (capability registration, the setup request, a channel type,
the identity and policy evaluator, the audit writer).

| Question | Decision |
|---|---|
| 1. Capability or mode | As recommended: a new capability `vpn-l2` |
| 2. Which side bridges first | As recommended: the server; the reverse direction later, sharing the wire |
| 3. Privilege for TAP and bridge | The **static pool** for now (admin-made, hardened and checked, §11.1). The helper's `open-tap` and `bridge-add` later, with the helper-side bridge allowlist and **no bridge creation** (§3) |
| 4. MAC assignment | As recommended: server-assigned, derived from the identity, one per session; pinned (§11.3) |
| 5. VLANs | **No tags in v1**; the VLAN is the bridge port's PVID and the TAP group (§4.2 example 2). 802.1Q on the wire is crs-enb8 (v0.5) |
| 6. Strict mode | **Reversed: on by default** (§4.1). Only unicast, ARP, DHCP and IPv6 ND pass; mDNS, SSDP and NetBIOS are opt-in per identity |
| 7. Per-frame L3 allow | **Reversed in part:** an optional, per-identity, **stateless** L3/L4 filter on frames using the shared allow/deny evaluator (§4.1); stateful filtering stays with the host's `nft` bridge family |
| 8. One mode per session | As recommended: yes in v1 |
| 9. Frame MTU | As recommended: the bridge's own |
| 10. IPv6 and ND | As recommended: IPv6 allowed with the RA guard on. A direct peer-to-peer path between nodes that can reach each other (IPv6 or hole punching), with the chisel session as the control plane, is crs-agsy and would take frames off the TCP carrier |
| 11. Naming | As recommended: `--vpn-l2`, `--vpn-l2-taps`, `--vpn-l2-tap`, `--vpn-l2-tap-fd`; capability `vpn-l2`; channel `vpn-frames@D`; request `vpn-l2-setup@D` |
| 12. Platforms | As recommended: Linux only in v1 |

## Consequences

- A client can join a remote LAN and take its DHCP lease, with ARP, broadcast, non-IP protocols and
  Wake-on-LAN working: the one thing the L3 VPN cannot do.
- It costs the properties 0007 was built for, in the one mode that asks for it: raw traffic
  through the server, TCP over TCP, whole-segment trust, and a bridge the admin owns. None of
  them is paid by a user of any other mode.
- A new trust boundary, the server's LAN segment, gets its own threat-model section
  ([4.8](../security/threat-model.md)); each of its rows is a requirement on the implementation.
- Wire and API additions are extension-only (0005): Go peers and `--extended`-less servers see no
  change, and the semver surface of `chisel_rs` grows only behind the existing `vpn` feature.
- After acceptance, and once the extension API (crs-3kjg) exists, implementation beads in the repository
  `chisel-rs-l2`, in this order: (1) the `FrameDevice` seam and the Linux
  TAP device with a socket-pair double; (2) the wire (`vpn-l2`, setup, the frame channel) with the
  policy grammar and the filters; (3) the server's TAP pool and session claim; (4) the client's
  `--vpn-l2-tap`; (5) the privileged CI job with a bridge and a DHCP exchange; (6) docs, stats and
  logging; (7) optional: the helper commands, `strict` mode, the reverse direction, a Windows
  adapter.
