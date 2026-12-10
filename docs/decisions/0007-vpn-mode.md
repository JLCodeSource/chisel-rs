# 0007: VPN mode over the SSH session (option A)

Status: accepted (bead crs-10g.2.1, parent crs-10g.2, epic crs-10g); implemented in part. Built:
the capability and wire (crs-10g.2.2), the server's egress forwarder (crs-10g.2.3), addresses and
policy (crs-10g.2.4), userspace mode and the packet-device engine (crs-10g.3). Open: UDP, ICMP and
MTU end to end (crs-10g.2.5), benchmarks (crs-10g.2.6) and the platform adapters (crs-10g.4, .5,
.14 to .16).

Amended by [0013](0013-reverse-vpn.md) (the reverse VPN supersedes the one-way rule, see
Consequences).

Amended by [0013](0013-reverse-vpn.md) (the reverse VPN supersedes the one-way rule, see
Consequences).

Builds on [0004](0004-embedding-api.md) (embedding API) and [0005](0005-extension-mode.md)
(`--extended`, the capability offer in `config`, `name@domain` wire names, extensions only add).
Go source references are relative to `upstream/chisel/`; protocol sections (§) refer to
[protocol.md](../protocol.md).

## Context

The maintainer wants "connect to a chisel server and get a VPN", with these decisions already made
(crs-10g.2 notes):

- **No WireGuard.** VPN traffic rides the existing chisel SSH session (option A): its key exchange
  and ciphers, and the client's ed25519 identity (crs-10g.6).
- **No TCP-over-TCP.** The carrier is TCP (WebSocket over TCP), so an inner TCP connection must not
  be tunnelled as IP packets: two congestion-control loops and two retransmission timers stacked
  on each other collapse throughput under loss ("TCP meltdown"). Start with **userspace
  networking** (crs-10g.3), which terminates TCP locally.
- **No privileges where avoidable**, on either side. The server egresses through a userspace
  forwarder: ordinary sockets, like today's `chisel` channels.
- **The same approach on every device:** one Rust engine with one packet interface ("give me a TUN
  file descriptor or a packet stream") and thin per-platform adapters that only obtain that fd and
  set routes. Userspace mode is the universal fallback and needs no adapter.

## Decision

### 1. Architecture: flows, not packets

```text
 apps ──► [TUN fd | packet stream]       [local SOCKS5/HTTP]          client
              │                                 │
        userspace TCP/IP stack (smoltcp)        │ (already terminated by the OS's TCP)
        terminates every TCP and UDP flow       │
              │ one SSH channel per flow ◄──────┘              one packet channel (ICMP)
  ════════════╪══════════ chisel SSH session over WebSocket ═══╪════════════
              ▼                                                 ▼         server
        egress forwarder: connect()/UDP sockets      unprivileged ICMP sockets
              │                                                 │
            destination                                     destination
```

The client engine owns a userspace TCP/IP stack (smoltcp, 0BSD) fed by a **packet device**: a TUN
file descriptor or a platform packet stream (§8). The stack accepts each new TCP connection and
UDP flow addressed to a VPN route, and the engine carries it to the server as an ordinary
**flow**. In pure userspace mode there is no device and no stack: the local SOCKS5/HTTP proxy
receives connections the OS has already terminated, and opens the same flows directly (§8,
crs-10g.3).

- **TCP:** the client stack completes the handshake locally only once the server has connected to
  the destination (§5), then pipes bytes both ways over one SSH channel. The server opens a plain
  TCP socket. Only bytes cross the tunnel; each side runs its own TCP, so there is no TCP-in-TCP.
- **UDP:** one SSH channel per (source, destination) flow, datagrams length-framed. The server uses
  a plain UDP socket. Idle flows close after `CHISEL_UDP_DEADLINE`, as chisel's UDP forwarding does.
- **Everything else** (ICMP echo for `ping`; later possibly other protocols) goes as IP packets on
  a single **packet channel** (§2.2), and the server answers from an unprivileged ICMP socket (§4).

So the server never sees the client's virtual IP packets for TCP or UDP. It sees "connect to
10.0.0.5:443 for this identity", which is what chisel already does, with the same unprivileged
code. This is the same split as Tailscale's userspace networking and tun2socks, with chisel's SSH
session as the transport.

A full layer-3 mode (raw IP packets in both directions, server-side TUN, NAT) is explicitly **out
of scope**: it is TCP-in-TCP, and it needs privileges on the server. If it is ever wanted it is a
separate extension (`vpn-l3`) with its own design.

### 2. Wire: channel types and framing

All names follow 0005 §4: `<name>@<domain>`, where `<domain>` is the project domain still open in
0005 (written `@D` below). The extension's capability name is `vpn`, version 1. Every channel and
request below is refused (channel open failure, request failure) unless `vpn` was agreed for the
session (0005 §4).

**Why not `tun@openssh.com`.** OpenSSH's `tun@openssh.com` (PROTOCOL §2.3) opens *a numbered TUN
device on the peer*: tunnel mode 1 (layer 3) or 2 (Ethernet), and a remote unit number, with
layer-3 data framed as `uint32 length, uint32 address family (2 or 24), packet`. Its meaning is
"the server creates or opens a TUN interface", which is privileged and is the model this design
rejects. Reusing the name would promise those semantics to anything that recognises it, and buys
no interoperability: chisel's SSH runs inside chisel's WebSocket, so no OpenSSH peer ever speaks
to it. We take the framing idea and use our own names.

#### 2.1 Setup: the `vpn-setup@D` global request

Sent by the client once after `config` succeeds and `vpn` was agreed, with `want_reply`.

- Request payload (JSON, so fields can be added in v1): `{"Routes":["10.0.0.0/8"],"Mtu":1500}`,
  the prefixes the client would like to reach, and its packet-device MTU.
- Success reply: `{"Address4":"100.64.3.7/32","Address6":"fd7a:...:7/128","Routes":[...],
  "Mtu":1400,"Dns":["10.0.0.53"]}`, which is what the server grants (§3): the client's virtual
  addresses, the routes it may use (the requested ones intersected with policy, or the policy's
  routes if none were requested), the packet-channel MTU, and optional resolvers.
- Failure reply: a reason string (`vpn not allowed for this user`), which the client logs and turns
  into a VPN error. Plain remotes in the same session keep working (0005 §3).

#### 2.2 Packet channel: `vpn-packets@D`

One per session, opened by the client after setup. No extra data. Channel data is a stream of
frames, in both directions:

```text
uint32  length N (big-endian, 20 <= N <= MTU)
byte[N] one IPv4 or IPv6 packet (the version nibble says which; no AF field, no link header)
```

A frame may span SSH data messages, and one message may carry several frames: SSH channel data is a
byte stream to the application. A length outside the range closes the channel (a framing error is
a bug, not loss). It carries ICMP/ICMPv6 only in v1. Anything else that arrives is dropped and
counted.

#### 2.3 Flow channels: `vpn-tcp@D` and `vpn-udp@D`

Opened by the client per flow. Extra data (JSON): `{"Dst":"10.0.0.5:443","Src":"100.64.3.7:51123"}`.
`Src` is informational (logs and stats); the server never uses it to route.

- `vpn-tcp@D`: after the open succeeds, the channel is the TCP byte stream, exactly like a `chisel`
  channel (protocol.md §5.4). EOF is half-close; a channel close is a reset. An open failure carries the dial
  error, so the client stack can answer the original SYN with a RST, or with ICMP unreachable for
  "no route".
- `vpn-udp@D`: datagrams framed as `uint16 length` (big-endian), then the payload, in both
  directions, up to `CHISEL_UDP_MAX_SIZE`. This is not chisel's gob framing (protocol.md §6): that exists for
  Go compatibility, and this channel never meets a Go peer.

Why not reuse the `chisel` channel and its `host:port` / `host:port/udp` destinations? It would
work on the wire, but 0005 forbids changing the meaning of an existing message, and the meaning
differs in two ways. VPN flows are authorised by the VPN policy (CIDR prefixes, §7), not by the
authfile's address regexes. And they belong to the VPN in stats and logs. Separate types keep the
plain path, and its parity tests, untouched.

#### 2.4 Session wiring

- `vpn` is offered as `{"vpn":[1]}` in `ChiselRsExtensions.Offer`, and accepted by an `--extended`
  server only when started with `--vpn` (§3) (0005 §2, §4).
- The client opens nothing VPN-related unless `vpn` was agreed **and** `vpn-setup@D` succeeded.
  Against a Go server, or a chisel-rs server without `--extended --vpn`, the VPN fails with
  "server did not negotiate the vpn extension (Go chisel, or chisel-rs without --extended --vpn)",
  and plain remotes still run (0005 §3).

### 3. Addressing and routing

Because the server egresses with its own sockets, the client's virtual address is not visible
beyond the server: it is the source address apps on the client see, and the key in server logs and
stats. Nothing on the wire depends on it. So:

- **The pool** is one IPv4 and one IPv6 prefix (crs-10g.2.4, review answer 2).
  - **Default:** a `/16` inside `100.64.0.0/10` (shared address space) and a ULA `/48` inside
    `fd00::/8`. Both are drawn from a SHA-256 of the server's host key fingerprint, not kept in a
    state file:
    - The pool is the same on every start with the same key (`--keyfile`, `--key`).
    - A server with a random key gets a new pool on each start. Its clients must accept a new
      fingerprint each time anyway.
    - Each server has its own pool, so it rarely collides with another chisel server, Tailscale
      (which uses all of `100.64.0.0/10`) or a CGNAT.
  - **`--vpn-pool`** (repeatable; `Config.vpn_pool`) replaces either family: IPv4 `/8` to `/30`,
    IPv6 `/16` to `/126`.
  - The server logs `VPN address pool <v4>, <v6>` when it starts listening.
- **Addresses are per identity.** Only key identities with a `vpn` entry have a VPN (0006 §8):
  password sessions get none, so there are no per-session addresses.
  - **Derived:** an identity's address comes from a SHA-256 of its *name*, not its key, so
    adding or replacing a key keeps the addresses. It is the same on every connection and every
    restart.
  - **Collisions:** the next free address is probed. Static addresses are placed first, then the
    derived ones in name order, so a new identity moves another only if both names hash to the
    same address.
  - **Excluded:** the network address and the IPv4 broadcast address are never given.
  - **Static:** `address4` and `address6` in the `vpn` entry fix an identity's addresses. Each
    must be inside the pool, not its network or broadcast address, and not already another
    identity's. Otherwise the file fails to load, like any invalid identities file, and a reload
    keeps the last good one.
- **Routes are the intersection of what the client asks for and what policy allows** (§7). The
  client installs only granted routes (TUN adapters) or accepts only flows to them (userspace mode).
  The server enforces policy on every flow open anyway, so a client that lies about its routes gains
  nothing.
- **Full tunnel** (`0.0.0.0/0`, `::/0`) is allowed when policy allows it. The adapter must exclude
  the chisel server's own address (and the proxy's, when there is one) from the VPN route, or
  traffic loops. That is part of every adapter's contract (§8).
- **DNS** (decided in crs-10g.2.4): the server grants resolvers in setup. It runs no DNS server
  and rewrites no names.
  - **Which resolvers:** an identity's own `dns` list in its `vpn` entry replaces the server's
    `--vpn-dns` (`Config.vpn_dns`). Each of an identity's own must be inside its `allow`, or the
    file fails to load. From `--vpn-dns`, an identity gets only the resolvers its `allow` reaches.
  - **None granted:** the reply has no `Dns`, and the client keeps its OS resolver.
  - **Client side:** the client engine (crs-10g.3) forwards queries to a granted resolver as
    `vpn-udp@D` flows. So a resolver is reached like any other destination, under the same
    policy. TUN adapters point the OS resolver at the granted resolvers (split DNS where the
    platform supports it).

### 4. The server's egress forwarder

Everything the server does for a VPN flow is what an unprivileged process can do:

- `vpn-tcp@D`: `connect()` with `CHISEL_DIAL_TIMEOUT`, then pipe. This reuses the existing dial
  and pipe code, so behaviour such as the dial-failure texts matches the `chisel` channel.
- `vpn-udp@D`: a connected UDP socket per flow, with chisel's UDP limits
  (`CHISEL_UDP_MAX_CONNS`, `_MAX_SIZE`, `_DEADLINE`, B-163).
- `vpn-packets@D`: ICMP echo through **unprivileged ICMP datagram sockets** (Linux `SOCK_DGRAM`
  ICMP, allowed by `net.ipv4.ping_group_range`; macOS allows them by default). The server rewrites
  the identifier and relays the reply back with the client's virtual addresses restored. If the
  platform refuses (ping sockets disabled, Windows), ICMP echo is unsupported: the forwarder logs
  it once per session and the client stack answers pings with ICMP "administratively prohibited".
  Other ICMP types and protocols are dropped and counted.

No TUN, no raw sockets, no NAT tables, no `CAP_NET_ADMIN` on the server.

### 5. TCP and UDP handling, and flow control

- **TCP connect semantics.** The client stack holds the incoming SYN, opens `vpn-tcp@D`, and
  completes the local handshake only on open success. On failure it answers RST (refused or timed
  out) or ICMP unreachable (policy). So an app sees "connection refused" for a closed port behind
  the VPN, as it would on a real network, instead of an accepted connection that drops at once.
- **Flow control is per flow.** Each TCP flow is its own SSH channel with its own SSH window, so a
  slow receiver backs up only its own flow. The client stack advertises a TCP window that reflects
  the channel's free space, and the server stops reading its socket when the channel's window is
  exhausted. A bulk transfer cannot starve an interactive session the way one shared packet queue
  would.
- **UDP and the packet channel never block.** Each has a bounded queue. When the SSH window or the
  queue is full, new datagrams or packets are **dropped** (tail drop, counted, debug-logged), as a
  router would. Waiting would hand the outer TCP's stalls to every flow.
- **Head-of-line blocking** remains: every flow shares one TCP connection to the server, so a lost
  outer segment delays all flows briefly. That is inherent in option A over WebSocket and accepted.
  The QUIC data path (crs-10g.10) is where that would be addressed.

### 6. MTU

- **TCP and UDP flows are unaffected by the tunnel's packet size.** TCP terminates in the client
  stack, so the TUN MTU only bounds local segments, and the byte stream is re-segmented into SSH
  packets (russh's maximum packet size) and WebSocket messages under `CHISEL_WS_READ_LIMIT`
  (512 KiB, B-167). UDP datagrams travel whole on their channel, up to `CHISEL_UDP_MAX_SIZE`.
- **The device MTU** (TUN adapters) defaults to 1500, so local apps and path-MTU discovery behave
  normally. Userspace mode has no device MTU.
- **The packet channel MTU** is granted in setup, default 1400, minimum 1280 (IPv6's minimum).
  ICMP payloads larger than it are answered by the client stack with ICMP "fragmentation needed" or
  "packet too big". The server never fragments.

### 7. Per-identity ACLs (with crs-10g.6)

VPN access is opt-in **per identity**, in the authfile. The schema itself belongs to the identity
design (0006, crs-10g.6.1); what VPN needs from it:

- a `vpn` entry per user or key, absent meaning "no VPN for this identity", which is a setup failure;
- `allow`: CIDR prefixes (and optionally ports and protocols, `10.0.0.0/8`, `10.1.2.3/32:443/tcp`)
  that this identity may reach, and that bound the routes it is granted;
- optionally static addresses, `address4` and `address6`, and resolvers, `dns` (§3).

The server checks every flow open and every packet against the session's identity's `allow`
list, and refuses with `prohibited` otherwise. The authfile's existing address regexes keep
governing plain `chisel` channels only. CIDRs, not regexes, because the destination is an IP and
port: prefix matching is exact, whereas unanchored regexes over addresses are the trap documented
in Go's `--authfile` help. Reloading the authfile applies to new flows, and closes the established
flows the new policy no longer allows (unlike Go's remotes, which a reload leaves running).

### 8. The platform adapter interface

The engine is one Rust crate, `chisel-rs-vpn` (internal), behind a `vpn` feature of `chisel-rs`
(off by default, so plain embedders do not build smoltcp). Its single seam to the platform:

```rust
/// A source and sink of IP packets: a TUN fd, a platform packet stream, or a test double.
pub trait PacketDevice: Send + 'static {
    /// One whole IPv4/IPv6 packet into `buf`, or an error when the device is gone.
    fn recv(&mut self, buf: &mut [u8]) -> impl Future<Output = io::Result<usize>> + Send;
    /// One whole IPv4/IPv6 packet out.
    fn send(&mut self, packet: &[u8]) -> impl Future<Output = io::Result<()>> + Send;
    /// The device MTU.
    fn mtu(&self) -> usize;
}
```

Provided implementations:

| Device | Where | Who obtains it, who sets routes |
|---|---|---|
| `TunFd::from_raw_fd(fd)` | Linux (a user-owned TUN, crs-10g.4), Android `VpnService`, iOS/macOS Network Extension packet tunnel (via `packetFlow` bridged to an fd or callbacks) | the platform adapter, from `VpnSetup` (below) |
| `Wintun` | Windows, through a privileged helper or service (crs-10g.5, crs-10g.14) | the helper |
| none: userspace mode, `VpnConfig { socks, http, .. }` | everywhere, unprivileged (crs-10g.3) | nobody: apps use the local SOCKS5 or HTTP proxy, or an embedder calls `Client::vpn_connect` |

**Userspace mode opens flows directly** (crs-10g.3). A proxied connection reaches the client
already terminated by the OS's own TCP on loopback, and the wire carries flows, not packets
(§1). So the SOCKS5 and HTTP `CONNECT` proxies, and `Client::vpn_connect` for embedders, open a
`vpn-tcp@D` flow per connection with no userspace stack in between. SOCKS5 `UDP ASSOCIATE` opens
a `vpn-udp@D` flow per destination, reusing the SOCKS5 relay of `--socks5-udp`. A name is
resolved by the client before its flow opens: through the granted resolvers, as `vpn-udp@D`
flows to port 53 (§3), or the OS resolver when none is granted. Of its addresses, the first
inside the granted routes is used. The stack (smoltcp) terminates the packets of a
device: TUN adapters (crs-10g.4) and `DeviceEnd`. This is where Tailscale needs its userspace
stack and chisel does not: Tailscale's transport is WireGuard packets.

The adapter's whole job is to obtain the device and apply `VpnSetup`: addresses, routes (minus the
server's own address), DNS and MTU. Everything else (stack, flows, policy errors, stats,
reconnects) is the engine's, identical on every platform. On a reconnect the engine keeps the
device and re-runs setup. If the granted addresses or routes change, it reports a new `VpnSetup`
for the adapter to re-apply.

### 9. Embedding API (0004)

Additive, extension-gated (0005 §7). As built in crs-10g.2.4 and crs-10g.3, in
`chisel_rs::client::vpn` (documented there, with an example):

```rust
pub struct VpnConfig { pub routes: Vec<Route>, pub mtu: usize,                      // non_exhaustive
                       pub device: Option<PacketDevice>, pub socks: Option<SocketAddr>,
                       pub http: Option<SocketAddr> }
// VpnConfig::new(device): a packet device; VpnConfig::default(): userspace mode
pub struct Route;            // "10.0.0.0/8".parse()?; addr(), prefix_len(), contains(ip)
pub fn packet_device(capacity: usize) -> (PacketDevice, DeviceEnd);  // DeviceEnd: the embedder's mpsc pair
pub struct VpnSetup { pub address4: Option<Ipv4Addr>, pub address6: Option<Ipv6Addr>,
                      pub routes: Vec<Route>, pub mtu: usize, pub dns: Vec<IpAddr> }  // non_exhaustive
pub enum VpnError { NotNegotiated, Refused(String), Failed(String) }                 // non_exhaustive

client::Config.vpn: Option<VpnConfig>   // requires extended = true, else Client::new fails
client::Client::vpn(&self) -> Option<Result<VpnSetup, VpnError>>   // the current connection's
client::Client::vpn_updates(&self) -> Option<VpnUpdates>   // next().await: each (re)connect's outcome
client::Client::vpn_connect(&self, dst: SocketAddr) -> io::Result<VpnStream>   // a vpn-tcp@D flow
server::Config.vpn: bool, .vpn_pool: Vec<String>, .vpn_dns: Vec<String>   // need extended (§3)
```

Differences from the first sketch:
- **The packet device is a pair of `mpsc` queues** (`packet_device`), not a trait object. A TUN
  adapter owns the `DeviceEnd`. Userspace mode is no device at all (`device: None`).
- **The `vpn` cargo feature** (crs-10g.3) keeps smoltcp out of plain builds, so it comes with
  the stack (§8), not with userspace mode, which needs none. It is additive and off by default
  (`chisel-rs-client/vpn`, forwarded as `chisel-rs/vpn`), adds no public item, and changes one
  behaviour: a packet device's TCP and UDP are terminated by the stack and carried as flows,
  where without it every packet crosses the packet channel and the server drops all but ICMP.
  CI builds, lints and tests it on, and `cargo semver-checks` runs with all features as well as
  the defaults.
- **`vpn_connect` errors are `io::Error`s** of the kind a local connect would give:
  `ConnectionRefused` for a closed port, `PermissionDenied` for the server's policy,
  `NetworkUnreachable` outside the granted routes, `NotConnected` without a VPN.
- **Addresses are plain `Ipv4Addr`/`Ipv6Addr`:** a client's address is always one host.
- **Errors:** the VPN never fails the client, so they are a `VpnError` from `vpn()`, not an
  `Error` variant.
- **Server settings** are flat fields, like the rest of `server::Config`, not a nested struct.

**CLI.** `chisel server --extended --vpn [--vpn-pool P]… [--vpn-dns R]…` (§3), and
`chisel client --extended --identity K --vpn-socks [ADDR:]PORT --vpn-http [ADDR:]PORT
[--vpn-route NET]… <server> [remote]…` for userspace mode (crs-10g.3), with either proxy or
both: with one, no remote is needed.
`--vpn-tun-fd N`, for an fd from a launcher (crs-a30v), carries the VPN over a TUN. With a proxy
or a TUN and nothing else to do (no remote, `--control` or `--vpn-offer`), the client exits
non-zero when the VPN cannot be set up (answer 4, B-395).

**The engine as built** (crs-10g.3, `crates/client/src/vpn/engine.rs`). smoltcp runs as a
medium-IP interface in "any IP" mode, with its own addresses (RFC 7600's `192.0.0.8`, RFC 6666's
`100::1`) as the gateway of default routes, so it accepts packets for every destination. The
engine reads the device's packets itself:

- a **SYN** is held while `vpn-tcp@D` opens (the route check is the same as `vpn_connect`'s). Then
  a socket listening on the destination takes it. Retransmitted SYNs wait for the open. A flow
  that fails is answered with RST (refused, timed out, any dial error), ICMP "network
  unreachable" (outside the routes) or "administratively prohibited" (the server's policy).
  The socket buffers are 64 KiB each way, and a flow's bytes cross only as the other side has
  room, so one slow app backs up its own SSH window only (§5);
- **UDP** is not given to smoltcp: each (source, destination) is a `vpn-udp@D` flow, opened at
  the first datagram, with a bounded queue (a full one drops), closed idle after
  `CHISEL_UDP_DEADLINE`, at most `CHISEL_UDP_MAX_CONNS` open, and its replies are built as
  UDP packets from the destination;
- **everything else** goes to the packet channel, unless it is over its MTU: then the device
  gets ICMP "fragmentation needed" or ICMPv6 "packet too big" naming that MTU (§6).

The stack's MTU is `VpnConfig.mtu` (1500 when `0`).

### 10. Test plan

None of this touches the parity suite: no `expectations/<combo>.txt` line changes, and the
extended-but-alone lane (0005 §5) must stay green with `vpn` compiled in.

- **Unit (Rust):** frame codecs (packet, UDP), setup JSON, route intersection, address derivation
  and collision probing, CIDR policy matching, ICMP identifier rewriting.
- **Engine, in process (no privileges):** a test `PacketDevice` that injects hand-built IPv4 and
  IPv6 packets, against an embedded server.
  - a SYN to a listening test socket completes and echoes bytes;
  - a SYN to a closed port gets RST;
  - a SYN to a disallowed prefix gets ICMP unreachable;
  - UDP round trips, and idle flows expire;
  - an oversized ICMP gets "too big";
  - backpressure: a slow reader does not delay another flow;
  - reconnect re-runs setup and keeps the device.
- **Extension suite (`conformance/ext/`, 0005 §6):**
  - rust-rust `TestExtVpn…` in userspace mode: `curl` through the VPN's SOCKS5 port to a test
    server behind the chisel server, UDP via a DNS-style echo, policy refusal, address stability
    per key, and a reload changing policy for new flows and closing the disallowed established ones;
  - go-rust / rust-go `TestExtVpnFallback…`: the VPN fails with the named error, and plain remotes
    in the same session work.
- **Linux TUN lane (CI, GitHub-hosted, `sudo` only to create a user-owned TUN once):** the same
  `curl` and `ping` through a real TUN device opened unprivileged by the client.
- **Benchmarks:** crs-10g.2.6 and crs-10g.11, GitHub-hosted runners only, as for all benchmarks.

## Consequences

- One engine and one wire protocol on every platform. The platform code is device and route
  plumbing only.
- No TCP-in-TCP, no privileges on the server, and none on the client in userspace mode.
- The VPN is NAT-like: clients reach destinations through the server. **Superseded by
  [0013](0013-reverse-vpn.md):** a client may now offer its own network, so destinations on the
  server side (through the server's proxies, or other VPN clients through the hub) can reach it.
  That is extended mode only, opt-in on both sides, and the forward direction here is unchanged.
  Peer-to-peer between clients, outside the server, is still not a goal.
- Each flow costs an SSH channel open (one round trip to the server) before the client's TCP
  handshake completes. A connection's first byte therefore takes one extra RTT, like any proxy.
- New dependency: smoltcp, behind the off-by-default `vpn` feature.

## Open questions for review

1. The `@D` domain (inherited from 0005).
2. Default pool `100.64.0.0/10`: it collides with Tailscale's (and with CGNAT) on machines that
   run both. Should the default instead be drawn from a random `/16` of `100.64.0.0/10` per server?
   *Answered:* yes, a `/16` inside `100.64.0.0/10` plus a ULA `/48` inside `fd00::/8`, derived from
   the server's host key fingerprint rather than drawn at random on each start (§3). The pool is
   then stable across restarts with the same key, with no state file to keep, and each server's
   pool rarely collides with another's or with Tailscale's. Merged in
   `crates/core/src/vpn/pool.rs`; see B-192 in `docs/behaviour.md`.
3. ICMP on Windows servers has no unprivileged route. Is "unsupported" acceptable there for v1?
   *Answered:* yes. Windows has no unprivileged ICMP sockets, so ping is unsupported on Windows VPN servers in v1;
   TCP and UDP flows are unaffected. The server logs `vpn: ICMP echo is unsupported on this
   server: <reason>` once. See B-194 in `docs/behaviour.md` and the `--vpn` help.
4. Should a client whose VPN cannot be set up exit (VPN as the reason for running), or keep running
   with plain remotes only? This design picks "keep running, log an error" for embedders, and makes
   the CLI exit when `--vpn-*` was the only thing asked for.

## Implementation order (after acceptance, against the existing child beads)

1. crs-10g.2.2: the `vpn` capability, `vpn-setup@D`, the three channel types and their framing,
   behind `--extended --vpn`, exercised with a test `PacketDevice` and stub egress.
2. crs-10g.2.3: the server's egress forwarder: TCP dial and UDP sockets through the existing code,
   the per-flow policy check, and unprivileged ICMP sockets.
3. crs-10g.3: userspace mode (SOCKS5/HTTP front, opening flows directly), then the client engine
   (smoltcp) for packet devices.
4. crs-10g.2.4: addresses, routes, DNS, and the flags.
5. crs-10g.2.5: UDP, ICMP and MTU end to end; then the platform adapters (crs-10g.4, .5, .14-.16)
   and crs-10g.2.6 (benchmarks, docs).
