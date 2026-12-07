# 0013: Reverse VPN, a client offers its own network

Status: proposed (bead crs-10g.17, epic crs-10g; also covers crs-10g.19 and crs-10g.20). Design
only; the orchestrator reviews it before any implementation bead is cut. The maintainer answered
the seven design questions on 2026-12-06; they are stated as decided in §1.

Builds on [0005](0005-extension-mode.md) (`--extended`, capabilities, `name@domain` wire names),
[0006](0006-client-key-identity.md) (key identities, the per-identity ACL model),
[0007](0007-vpn-mode.md) (the forward VPN: flows, the egress forwarder, the pool, per-identity
`vpn` policy) and [0011](0011-dynamic-mappings.md) (rule objects, the internal-address rule).
**It supersedes the one-way consequence of 0007**: destinations can now reach clients, when a
client offers its network. Go source references are relative to `upstream/chisel/`; protocol
sections (§) refer to [protocol.md](../protocol.md). `@D` is the runtime `--extension-domain`
(0005 §4); it is never written into code or docs as a literal.

## Context

0007 lets a client reach destinations through the server. The maintainer wants the opposite as
well, and sees it as the more useful direction: a client behind NAT offers a VPN into its own
network, so whoever is on the server side reaches hosts on the client's LAN, as `R:` remotes do
for single ports today, but for whole prefixes.

Every piece exists already; the new part is who plays which role:

| Piece | Forward VPN (0007) | Reverse VPN (this design) |
|---|---|---|
| Flow channels `vpn-tcp@D`, `vpn-udp@D` | opened by the client, accepted by the server | opened by the server, accepted by the client |
| Egress forwarder (dial, pipe, UDP sockets, limits) | on the server | on the **client** (same code) |
| Policy check, internal-address rule (crs-t6dx), port and protocol limits (crs-0q7l) | per identity, on the server | on both sides |
| Identity, pool addresses | 0006, 0007 §3 | the same |

## Decision

### 1. What the maintainer decided

Each answer, with the reason it stands.

1. **Consumers: both.** Apps on the server host reach an offered network through server-side
   SOCKS5/HTTP proxies (§5). Other VPN clients reach it through the server, which routes between
   them (hub, §6). The proxies are built first. *Why:* the proxies need no client-side VPN
   engine, no privileges and no addresses, so they prove the wire and the policy alone; the hub
   then reuses them.
2. **Offering: both sides must agree.** The client declares what it offers (`--vpn-offer
   192.168.1.0/24`); the server must also authorise that identity to offer those prefixes (§3).
   *Why:* a client must never publish a network by itself (it could claim `10.0.0.0/8` and
   capture other users' traffic), and the server must never reach into a client that did not
   choose to expose it.
3. **Access: per identity, plus lists on both sides.** The identities file says per identity
   which offered networks it may reach; password users never may (0006 §8). Allow and deny lists,
   with wildcards, on both sides cover who may access and what may be accessed (§10, crs-10g.19).
   *Why:* the grant bounds a consumer; the lists let the offering side (who knows its LAN) refuse
   without the server operator's help.
4. **Client-side safety: the same rules as the server.** The client's forwarder refuses loopback,
   link-local and metadata addresses unless an offer rule names them, and applies port and
   protocol limits as in crs-0q7l (§4). *Why:* the server is the one asking the client to connect
   somewhere; the client must not trust it more than the server trusts a client.
5. **Overlapping offers: refuse the second.** It is logged on the server, and the offering
   client is told, so its CLI reports it (§7). *Why:* routing is by destination address (§5, §6),
   so every address needs exactly one owner; silently merging two LANs that both use
   `192.168.1.0/24` would send traffic to the wrong site.
6. **Offering client offline: flows fail at once.** They never fall back to the server's own
   egress (§8). *Why:* a fallback would send "the office printer" to whatever the server's network
   has at that address, a confidentiality and integrity bug.
7. **The server stays unprivileged: proxies only in v0.3.** The other options are recorded in §11
   (crs-10g.20). *Why:* 0007's no-privilege rule is a core promise; none of the alternatives is
   needed to prove the feature.

Extended mode only (0005): Go peers are unaffected, and nothing here changes the plain
protocol.

### 2. Wire: the `vpn-offer` capability

A new capability, `vpn-offer`, version 1, offered in `ChiselRsExtensions.Offer` like `vpn` (0007
§2.4). The server accepts it only when started with `--extended --vpn-offer`, and **only when
`vpn` is also agreed** (identities, the pool and derived addresses come from `vpn`'s
machinery). A client that offers nothing never uses it. Names follow 0005 §4; `D` is the runtime
domain:

| Name | Kind | Direction | Use |
|---|---|---|---|
| `vpn-offer@D` | global request, want reply | client to server | declare (replace) the offered prefixes |
| `vpn-tcp@D` | channel | **server to client** (new direction) | one TCP flow into the offered network |
| `vpn-udp@D` | channel | **server to client** (new direction) | one UDP flow into the offered network |

The flow channels keep their 0007 §2.3 extra data and framing exactly; only the opener changes.
The extra data gains optional informational fields, ignored by a peer that does not know them:
`{"Dst":"192.168.1.5:22","Src":"100.64.3.9:51123","Via":"alice"}`. `Via` is the consumer's
identity name, or `proxy` for a server-side proxy (whose `Src` is the local peer address). The
client never uses either field to route, only for logs and for source-list matching (§10).

**Why the same channel names.** The flow is the same object; a new name would double the code
with no gain. The direction is the only difference, and SSH already allows either side to open a
channel. A client rejects a `vpn-tcp@D` or `vpn-udp@D` open unless `vpn-offer` was agreed, so a
server that was not negotiated with cannot make the client dial anywhere. An open for a
destination outside the **accepted** offers is refused with `prohibited`, whatever the server
says (§4).

**`vpn-offer@D` request** (JSON, additive fields): sent after `config` succeeds, after
`vpn-setup@D` when there is one, and again on every reconnect. It carries the *whole* set of
offers; a later request replaces the earlier one.

```json
{"Offers":[{"Net":"192.168.1.0/24","Ports":"22,443,3389","Proto":"tcp"},{"Net":"10.9.0.0/16"}]}
```

`Ports` and `Proto` are the 0011 §3 grammar (ports and inclusive ranges, `tcp`, `udp` or
absent); absent means all.

**Reply:** every offer is judged on its own, so a partial success is a success:

```json
{"Accepted":[{"Net":"10.9.0.0/16"}],
 "Refused":[{"Net":"192.168.1.0/24","Code":"overlap","Reason":"overlaps an offer by another identity"}]}
```

`Code` is one of `not-authorised`, `overlap`, `invalid` (§7); the request itself fails only for a
malformed payload or when the identity has no offer rights at all. The reply never names the other
identity of an overlap: the offerer learns that the range is taken, not by whom (the server log
names both).

**Version negotiation and Go.** Against a Go server, or a chisel-rs server without
`--extended --vpn-offer`, `--vpn-offer` fails with `server did not negotiate the vpn-offer
extension (Go chisel, or chisel-rs without --extended --vpn-offer)`, and plain remotes in the same
session keep running (0005 §3). The Go wire is untouched.

### 3. Declaring and authorising an offer

**Client.** `--vpn-offer NET[:PORTS][/PROTO]`, repeatable (`--vpn-offer 192.168.1.0/24:22,443/tcp`).
The offered prefix must be a canonical CIDR (host bits clear), IPv4 or IPv6, and is the only
thing a client can broaden by flag: there is no `--vpn-offer-all`. The embedding API (0004) has
`client::Config.vpn_offer: Vec<Offer>` and `Client::offers() -> Option<Result<OfferStatus, OfferError>>`
(`OfferStatus { accepted: Vec<Offer>, refused: Vec<(Offer, RefusalCode)> }`), `#[non_exhaustive]`
like the rest, and requiring `extended`.

**Server.** In the identities file (0006 §2), inside the identity's `vpn` entry (0007 §7), using
the rule objects of 0011 §3:

```json
"office-gw": {
  "keys": ["ssh-ed25519 AAAA… office-gw"],
  "vpn": {
    "offer": [
      {"to": "192.168.1.0/24", "ports": "22,443,3389", "proto": "tcp"},
      {"to": "10.9.0.0/16"}
    ],
    "reach": [{"from": "home-*", "to": "192.168.50.0/24"}],
    "deny":  [{"to": "192.168.1.1/32"}]
  }
}
```

- **`offer`** (new): the networks this identity may offer. The grammar is the 0011 rule: `to` is
  a CIDR (a host as `/32`, `/128`), `ports`, `proto`. An absent or empty `offer` means the identity
  may not offer (deny by default, 0006 §8). The vpn entry no longer requires `allow` when `offer`
  or `reach` is present; `allow` keeps meaning "reach by server egress" and an entry with none of
  the three keeps failing the load as today.
- **`reach`** (new): offered networks this identity may reach, as a consumer (§6). `from` is an
  identity-name glob (§10), `to`, `ports` and `proto` as above.
- **`deny`** (new, crs-10g.19): rules that win over every allow-type entry of this identity, in
  both directions (§10).
- Unknown fields fail the load, and an invalid or non-canonical prefix fails it too, as 0006 §2
  requires. A reload applies to new flows and offers at once, and a removed `offer` rule releases
  that claim: new flows fail, established flows continue to their end (0007 §7).

**What is accepted.** An offer is accepted when it lies wholly inside one `offer` rule of the
identity (containment, not intersection: a broader request is refused, never silently
narrowed) and the ports and protocol are a subset of that rule's. `invalid` covers: the default
route (`0.0.0.0/0`, `::/0`; v1 refuses it, see open question 2), a prefix inside the VPN pool
(0007 §3), the server's own listen address, and unspecified or multicast ranges. Loopback,
link-local and metadata prefixes (§4) are accepted only when an `offer` rule names them, wholly
inside the blocks of the crs-t6dx rule.

**Password users never offer** (0006 §8: extension features are for key identities). A password
session that sends `vpn-offer@D` gets the request failure `vpn-offer not allowed for this user`.

### 4. The client's egress forwarder and its own safety rules

The code that dials and pipes is 0007 §4's, moved so the client and the server share it (its
implementation bead moves it out of the server crate; behaviour does not change):
`vpn-tcp@D` is `connect()` with `CHISEL_DIAL_TIMEOUT` then a pipe, `vpn-udp@D` a connected UDP
socket per flow within `CHISEL_UDP_MAX_CONNS`, `_MAX_SIZE` and `_DEADLINE`. Reverse flows use
destination **IP literals only**: the server sends `Dst` as an address, never a name, so there is
no resolution on the client (and so no rebinding window, 0011 §3).

For every incoming open the client runs the shared check (`chisel_core::prefix`, the one 0011 §3
and 0007 §7 already share), in this order:

1. **Parse** `Dst`; anything that is not an IP and port is refused.
2. **Is it inside an accepted offer** (§2)? If not, `prohibited`. A server cannot make the client
   dial an unoffered address, even a compromised one.
3. **Internal addresses** (crs-t6dx): loopback, link-local (cloud metadata at `169.254.169.254`),
   unspecified, and IPv4-mapped forms are refused unless an accepted offer's prefix lies wholly
   inside that block. `--vpn-offer 192.168.0.0/16` never reaches `127.0.0.1` or the router's
   link-local; `--vpn-offer 127.0.0.1/32:8080/tcp` does reach that one service.
4. **Ports and protocol** (crs-0q7l): the destination port and protocol must be inside the offer's
   `Ports` and `Proto`.
5. **The client's lists** (§10): its deny list, then its allow list when it has one.

Refusals are channel open failures (`prohibited`), the server maps them to a clear error at the
consumer (§5, §6), and the client logs each at warn with the offer and the reason.

### 5. Server-side proxies

Applications on the server host consume an offered network through two listeners:
`--vpn-offer-socks [ADDR:]PORT` (SOCKS5: `CONNECT`, and `UDP ASSOCIATE` as 0007 §8's userspace
mode does) and `--vpn-offer-http [ADDR:]PORT` (`CONNECT`). They reuse the 0007 §8 front-end
code: the difference is that a connection opens a `vpn-tcp@D` channel **towards a client**, not
towards the server's own egress.

- **Routing is by destination address.** The proxy takes the destination IP and finds the offer
  that contains it. Offers never overlap (§7), so the owner is unique, which is why overlap is
  refused rather than resolved by order.
- **Names** are not resolved by the proxies in v1: the proxy accepts IP literals only, and answers
  a name with SOCKS5 reply `address type not supported` / HTTP 400 and a message saying so. See
  open question 3 for the planned form.
- **Not in any offer:** the proxy is for offered networks only; it never becomes an open proxy to
  the server's own egress. SOCKS5 reply `network unreachable`, HTTP 502.
- **Who is the consumer.** A proxy has no SSH identity. Its connections come from the reserved
  source `@local` in policy (§10), and a proxy reaches an offer only when the server's policy
  file (§10) has an allow rule with `from: "@local"` for it. No rule, no access. This is
  deliberately a server-operator decision, not something an offerer can grant.
  **Named consumers (crs-wwxa.19, B-320).** `--vpn-offer-consumers FILE` replaces the single
  `@local` with named consumers: SOCKS5 username and password, or HTTP `Proxy-Authorization:
  Basic`, select one, and its own `allow` and `deny` rules decide what it reaches; an
  unauthenticated request is refused. Options weighed: one shared proxy password (tells nobody
  apart); the identities file (key identities only, 0006 keeps passwords out of it); a Unix socket
  with peer credentials (strongest on a shared host, but a second listener type and Unix only:
  a follow-on). Passwords are plaintext in the file, as in the authfile, so the file must be
  mode `0600`; it is not reloaded.
- **Binding.** Defaults to `127.0.0.1`. Any other address is allowed only explicitly, and logs a
  warning that anyone who can reach the port is `@local`.
- **Errors reach the app in its own protocol:** policy refusal is SOCKS5 `connection not allowed`
  / HTTP 403; client unreachable (§8) is `host unreachable` / 502; a dial failure on the client
  carries its text, as a `chisel` channel does; a client refusal (§4) is `connection not allowed`
  / 403.
- **Limits:** `--vpn-offer-max-flows N` (default 1024) per offering identity bounds concurrent
  TCP flows; UDP uses `CHISEL_UDP_MAX_CONNS`. Beyond the limit, new flows are refused rather than
  queued.

### 6. Hub routing to other VPN clients

A VPN client B (0007 §1) opens `vpn-tcp@D` / `vpn-udp@D` to a destination as before. The server
decides where it goes:

1. If the destination lies inside an **owned** offer (§7, §8), the flow is a reverse flow: the
   server checks that B's identity has a `reach` rule whose `from` matches the offerer's name and
   whose `to`, ports and proto cover the destination, then opens `vpn-tcp@D` towards the offerer
   and pipes the two channels. B's flow never touches the server's egress.
2. Otherwise it is a normal 0007 flow, checked against B's `vpn.allow`.

An owned offer **always wins over egress**, even when B's `allow` covers the same prefix (§8 says
why). If B has no `reach` rule for it, the flow is refused `prohibited`; it is not retried as
egress.

**Routes.** `vpn-setup@D` grants `Routes` as the requested ones intersected with `allow` **plus**
the `to` prefixes of B's `reach` rules, taken from the identities file and not from live offers
(0007 §3). So a TUN adapter installs the route once, and a prefix offered later only makes
the flow start working; nothing has to push route updates to B (which 0007 does not have).

**Self.** A client reaching its own offered prefix through the server is refused (`prohibited`),
rather than hairpinned back.

**The offerer sees** `Src` as B's pool address and `Via` as B's identity, never B's real network
address (0007 §3); a client's source list (§10) matches on those.

**Not in v1:** ICMP and the packet channel (`vpn-packets@D`). A reverse VPN carries TCP and UDP.
Ping to an offered host is out, since the proxies cannot carry it anyway; it would be a reverse
packet channel in a later version of the capability.

### 7. Overlap refusal, and how the client's CLI is told

- **The rule.** An offer overlaps when its prefix contains, is contained in, or equals an
  **owned** offer of another identity, or one this identity owns with a different rule. Overlap
  within one identity's own set is merged, not refused. IPv4 and IPv6 are separate spaces.
- **First come, first owned.** Ownership starts when the offer is accepted and is described in §8.
  The second claimant gets `Code: "overlap"` for that offer; its other offers are unaffected.
- **Server log:** `vpn-offer refused: 192.168.1.0/24 for "home-b" (key SHA256:…) overlaps "office-gw"
  (192.168.1.0/24)`, at warn; accepted offers at info (§12).
- **Client log and CLI:** the client prints `error: server refused offer 192.168.1.0/24: overlap
  (the range is offered by another client)` for each refusal, and `info: offering 10.9.0.0/16`
  for each accepted prefix. With `--vpn-offer` as the only thing asked and **all** offers refused,
  the CLI exits non-zero (0007 open question 4, the same choice). With some accepted, or with
  other remotes, it keeps running. Embedders read `Client::offers()`.
- **Wrongly overlapping address space is common** (every home LAN is `192.168.1.0/24`). The
  operator's tool is the identities file: only authorise a client for the range that is really
  its own, or give each site its own range.

### 8. Offline behaviour

- **Ownership outlives the session** for a **hold time**: `--vpn-offer-hold` (default `10m`).
  When the offering client's last session ends, its offers stay owned (so a second claimant is
  still refused, and the reverse path is not silently re-pointed), then are released.
- **While the owner is offline, flows to its prefixes fail at once**: no connect attempt, no queue.
  A proxy answers `host unreachable` / 502, a hub consumer's flow is refused so its client stack
  answers ICMP host unreachable (0007 §9). It **never** falls back to the server's egress.
- **Restart-safe.** The server cannot remember claims across a restart, so the rule is stricter
  than ownership: any destination inside a prefix that **any** identity's `offer` rule authorises is
  *reserved*. Reserved and unowned also fails at once (network unreachable); it is never egressed.
  A server operator who wants egress to a prefix some identity may also offer gets a load-time
  warning (`allow` overlapping another identity's `offer`) and must resolve it in the file.
- **Reconnect.** The client resends `vpn-offer@D` (§2) on every connection and retakes its own
  owned offers without a refusal. Established flows die with the old session (a channel close is
  a reset, 0007 §2.3). A second concurrent session of the same identity shares the identity's
  offers; the newest session serves new flows, older ones finish theirs.

### 9. Addressing

No new addresses. Pool addresses (0007 §3) identify consumers (`Src`, logs); offered prefixes
are the client's real ones and live beside the pool, which is why an offer inside the pool is
refused (§3). Offered prefixes are *not* NATed or rewritten. The consumer sees the real host
addresses (`192.168.1.5`), and the offering client's forwarder connects from its own address.

### 10. Allow and deny lists with wildcards (crs-10g.19)

**What the lists decide.** Beyond the per-identity grants (`allow`, `offer`, `reach`), both the
server and the offering client keep lists over two things: **who** may access (a source) and
**what** may be accessed (destination address, ports, protocol). Entries may use wildcards. **A
deny entry wins over any allow entry.**

**Proposed syntax.** One rule grammar, in JSON objects (identities and policy files) and in a
compact string form (flags, one line per rule in a text file). Both parse to the same value.

```text
[FROM ->] TO [:PORTS] [/PROTO]
```

```json
{"from": "ops-*", "to": "192.168.1.0/24", "ports": "22,443", "proto": "tcp"}
```

- **`from`** (who), optional, default `*`: an identity name or glob (`*` matches any run of
  characters, `?` one, nothing else; no regexes, the trap documented in Go's `--authfile`
  help); the reserved sources `@local` (server proxies, §5) and `@any`; or a source CIDR
  (`100.64.0.0/16`) matched against the consumer's pool address.
- **`to`** (what): a CIDR; a host as `/32` or `/128`; **octet wildcards** as sugar for CIDR on
  whole octets only (`10.*` is `10.0.0.0/8`, `10.1.*.*` is `10.1.0.0/16`, `192.168.1.*` is
  `192.168.1.0/24`); or `*` for any address. IPv6 is CIDR only. A pattern such as `10.*.1.*` that
  cannot be a CIDR fails the load. *Why:* CIDR is exact, shares one type with crs-bv42, and a
  wildcard that is not a prefix would need a second matcher with its own bugs; whole-octet sugar
  gives what the maintainer asked (`10.*.*.*`) at no semantic cost. Host-name rules
  (`*.svc.example.com`, 0011 §3) stay mapping-only: VPN flows carry IPs.
- **`ports`, `proto`:** 0011 §3 grammar, unchanged; absent means all.

**Where the lists live.**

| Side | Per identity | Global |
|---|---|---|
| Server | `deny` (and `allow`, `offer`, `reach`) in the identity's `vpn` entry | `--vpn-policy FILE`, a JSON file `{"allow":[…],"deny":[…]}` of rules with `from`, read with the identities file and reloaded the same way (0006 §5) |
| Client | n/a | `--vpn-offer-allow RULE` / `--vpn-offer-deny RULE`, repeatable, and `--vpn-offer-policy FILE` (same JSON, same reload on SIGHUP) |

**Evaluation order**, the same function on both sides, in `chisel_core::prefix`:

1. Route: is the destination in an offered prefix? (selection, not a policy decision.)
2. **Internal-address rule** (crs-t6dx): refused unless the grant names the block. This is
   checked first, so a wildcard in a list cannot reopen it.
3. **Deny lists**: the global deny, then the identity's `deny`. Any match refuses.
4. **Allow**: the identity grant (`allow`, `reach`, `offer`) AND the global allow list when one
   exists. When no global allow list exists, only the grant applies. Both must permit.
5. **Ports and protocol** (crs-0q7l) are part of each rule's match, so a rule for `:443/tcp` never
   admits UDP.

**Who it speaks for on the client.** The client sees the consumer's identity only as the server
reports it in `Via` (§2). That is trusted for logging and for source lists, but it is the server's
assertion: a client's source list protects against *honest* servers asking for the wrong people,
not against a compromised server. Its destination lists and offer prefixes are enforced
independently of that trust (§4).

**Reload.** Lists are read from the live index per flow, so a reload affects new flows and
offers, as 0007 §7 says. Established flows are not cut off by a list change; revoking a key still
closes its sessions (0006 §5).

**What is logged on a denial.** One line at warn: `vpn denied: <side> <identity> (key SHA256:…)
<src>-><dst>:<port>/<proto> by <deny[n] | no allow rule | internal address | port/proto | client
list>`. A repeat of the same (identity, destination, reason) within a minute is counted and logged
at debug, with the count in the next warn, so a scan cannot flood the log.

**Same model for the forward VPN and mappings?** Yes for the shape, no for a rewrite.

- **Forward VPN (0007 §7):** adopt the grammar and the evaluator. `allow` entries already are
  `CIDR[:port/proto]`; they are the compact form of this rule, so they stay valid. Add the
  `deny` sibling and the global policy file. This is additive and affects only extended mode.
- **Mappings (0011 §3):** the `forward` and `reverse` rule objects keep their field names. Add the
  `deny` sibling and evaluate through the same function, so an operator learns one deny
  model; the bind addresses of `reverse` rules stay mapping-specific.
- One implementation (`chisel_core::policy`, built on `prefix` and the crs-bv42 CIDR type) is the
  point; the three files can differ in which fields they accept. Moving 0007 and 0011 onto it is
  its own bead (§14), after the reverse VPN has proved it.

### 11. Server-side options beyond proxies (crs-10g.20)

Answer 7: the server stays unprivileged, proxies only. For apps on the server that cannot be
pointed at a proxy, these are the options, for a later bead to pick.

| Option | Privileges | Platforms | Effort | Risks |
|---|---|---|---|---|
| **A. Per-app proxy settings, or a proxychains-style wrapper** (`proxychains`, `LD_PRELOAD`, an app's own `ALL_PROXY`) | none | any with the wrapper | none: a docs recipe | static binaries and Go programs ignore `LD_PRELOAD`; UDP and ICMP unsupported; the app must cooperate |
| **B. Transparent proxy via `nftables`/`iptables` redirect** into the proxy (`OUTPUT` chain `REDIRECT` for offered prefixes, original destination via `SO_ORIGINAL_DST`) | admin installs rules once; the chisel server stays unprivileged | Linux | medium: a transparent listener mode, a rules helper | TCP only without `TPROXY` (which needs `CAP_NET_ADMIN`/`CAP_NET_RAW` on the socket); rules are static against dynamic offers; a misconfigured rule loops or black-holes traffic |
| **C. A TUN device created once by an admin** (`ip tuntap add … user chisel`, as crs-10g.4 does for the client), opened by the unprivileged server, with the client engine (smoltcp) terminating flows and carrying them as reverse flows | admin creates the device and routes once | Linux; macOS and Windows need their own adapters | medium-high: the engine is the one from crs-10g.3, so mostly wiring | routes are static (policy-allowed prefixes, not live offers); one more device the operator must keep consistent |
| **D. A small privileged helper owning the TUN** (as crs-10g.5) | the helper is privileged | Linux, macOS, Windows through their helpers | high | privileged code and an IPC to review; the dynamic routes the helper can add are the only thing that makes it better than C |
| **E. `tun2socks` (or `hev-socks5-tunnel`) pointed at `--vpn-offer-socks`** | the tool, not chisel, needs privileges | Linux, macOS | none: a docs recipe | a third-party tool; UDP depends on it; one more moving part |
| **F. A network namespace** whose default route is a TUN or `tun2socks`, apps run inside it (`ip netns exec`) | admin | Linux | low once C or E exists | per-app wrapper; DNS and `/etc` handling inside the namespace |

**Recommendation.** For v0.3 ship **A and E as docs** (no code, no privilege, covers most
needs). The one follow-on bead is **C**: it matches the model the maintainer already accepted for
the client (an admin-created TUN, 0007 §8, crs-10g.4), carries UDP, reuses the existing engine,
and keeps the server unprivileged. B is cheaper but TCP-only; D waits until dynamic routes are
wanted. The follow-on bead is filed with this design (the bead id is in the PR).

### 12. Logging

- **Server, info:** offer accepted (identity, key fingerprint, prefix); owner offline (`offers of
  "office-gw" held for 10m`); released; proxy listener started.
- **Server, warn:** offer refused (with both identities for an overlap), a denial (§10), an
  open refused by the client, a non-loopback proxy bind.
- **Server, debug:** each routed flow (consumer, owner, destination, bytes at close), repeated
  denials.
- **Client, info:** accepted offers, the `Via` and destination of each incoming flow at debug.
- **Client, error/warn:** refused offers (`code` and reason), each refused incoming open with the
  rule that decided it.
- Every grant and refusal carries the identity name and key fingerprint (0006 §8, audit).

### 13. Test plan

None of this touches the parity suite: no `expectations/<combo>.txt` line changes, and the
extended-but-alone lane (0005 §5) must stay green with `vpn-offer` compiled in.

- **Unit (Rust):** rule grammar (compact and JSON), octet-wildcard to CIDR, glob matching,
  evaluation order (internal address first, deny wins, ports and proto), overlap detection (equal,
  contain, contained, IPv4/IPv6 apart), `offer` containment, the reserved-prefix rule, `vpn-offer@D`
  JSON, hold-time release.
- **In process (no privileges), against an embedded server and a raw test client:**
  - an accepted offer, a flow through the SOCKS5 proxy to a test server on the client side, echo;
  - a second client's overlapping offer refused with `overlap`, and the first's unaffected;
  - offline: flows fail at once (bounded in time), never reach a server-side listener on the same
    address;
  - client refusals: an open for an unoffered address, for `127.0.0.1` without a naming rule, for a
    denied port, for a name;
  - hub: B reaches A's prefix with a `reach` rule, is refused without one, and its own `allow`
    prefix never overrides an owned offer;
  - reload: a revoked `offer` stops new flows only; a new `deny` stops new flows only.
- **Extension suite (`conformance/ext/`, 0005 §6), rust-rust:** `TestExtVpnReverse…`: `curl`
  through the server's SOCKS5 and HTTP proxies to a test server behind the client; UDP echo; the
  overlap error text on the second client's stderr and its exit code; offline failure time;
  hub between two clients; deny wins; a reload; a client with password auth refused.
- **go-rust / rust-go `TestExtVpnReverseFallback…`:** `--vpn-offer` fails with the named error, and
  plain remotes in the same session work.
- **behaviour.md:** rows for each refusal reason, the log lines and the CLI exit rule; checked by
  `scripts/behaviour-check`.

### 14. Implementation order

1. **Policy core** (crs-10g.19's core): the rule grammar and evaluator in `chisel_core`, with
   `deny` and global files, used first by the new `offer`/`reach` fields; the owned-offer
   registry with overlap and reserved prefixes.
2. **Wire and client acceptor:** the `vpn-offer` capability, `vpn-offer@D`, the shared egress
   forwarder moved out of the server, the client accepting server-opened flows with §4's checks;
   in-process tests with a raw server.
   *Done (crs-10g.22), with these choices:* the client's offers are `VpnConfig::offers` (the
   VPN's own settings), not a field of `Config`; they are sent after `vpn-setup@D` whether or
   not it succeeded, so an identity that only offers needs no `allow`; the exit forwarder was
   already in `chisel_tunnel` (`tcp::connect_within`, `stats::counted_pipe`,
   `udp_flows::serve_connected`), and the last piece, the connected UDP socket, is now
   `udp::connected`, shared by the server, the client's `R:` `/udp` mappings and the reverse
   VPN; the client logs a refused flow at info (it has no warn level); the server's
   `vpn_offer` setting is in the library `Config` only, its flag arrives with the proxies (step 3).
3. **Server proxies (first consumer):** SOCKS5 and HTTP routing by destination, offline
   behaviour, limits.
   *Done (crs-10g.23), with these choices:* `Offers::open` (`crates/server/src/offer_flows.rs`)
   is the one router; the proxies are `offer_proxy.rs` over it, and share the HTTP `CONNECT`
   head parser with userspace mode (`chisel_tunnel::http_connect`). There is no policy file
   yet (§10 is crs-10g.19's), so `@local`'s allow list is `--vpn-offer-local`, repeatable,
   written without its source; the file will replace it. *Done (crs-pj0a):* the file's `@local` allow rules join the flag's, its `@local`/`@any` deny rules win, and a reload applies at once; the flag stays as sugar. SOCKS5 `UDP ASSOCIATE` was left for
   crs-0kxg, which serves it (B-265): the same relay and association code as userspace mode,
   with a `vpn-udp@D` flow to the owner per destination. A VPN client's own flow into
   an offered or offerable prefix is refused now rather than egressed (B-254), and step 5
   replaces the refusal by routing to the owner. ICMP through the VPN to those prefixes is not
   checked yet.
4. **Client CLI and embedding API:** `--vpn-offer`, refusal reporting, exit rule; the ext suite
   for the proxies.
   *Done (crs-10g.24), with these choices:* the embedding API was already there from step 2
   (`VpnConfig::offers`, `Client::offers()`), so this step is the CLI: `--vpn-offer`
   (B-280) and the report and exit rule (B-281). The refusal is logged as `VPN: server refused
   offer NET: CODE (reason)` with the server's own reason text, not the parenthetical of §7's
   example. The exit rule polls `Client::offers()`; it ends the client for every outcome
   with no accepted offer (all refused, the request refused, not negotiated), not only
   all-refused.
5. **Hub routing:** `reach`, routes in `vpn-setup@D`, the owned-offer-wins rule, tests.
   *Done (crs-10g.25), with these choices:* `Offers::open_hub` (`offer_flows.rs`) is the one
   hub router, beside `Offers::open`: it picks the owner, refuses self, and evaluates the
   consumer's `reach` and `deny` with the owner's name as the rule's `from`. The session asks it
   first, and a flow outside every offer falls through to egress under `allow`, so the owned
   offer wins and nothing is retried as egress (B-290 to B-294). The offerer's `Src` is the
   consumer's pool address with port 0 (the port of a flow is not known to the server), and
   `Via` its identity. A reload that revokes a `reach` rule does not yet close the hub flows it
   admitted (`LiveFlows` re-checks `allow` only): file it as its own bead. The global lists
   (§10) are crs-10g.19's, so hub flows are checked against the identity's grant alone.
6. **Lists on forward VPN and mappings** (§10): move 0007 §7 and 0011 §3 onto the shared
   evaluator.
7. **The follow-on from §11** (option C).

## Consequences

- 0007's "destinations cannot reach clients" is superseded (and amended there): in extended mode
  with `vpn-offer`, a client's offered network is reachable from the server side. Peer-to-peer
  between clients is still not a goal; the hub goes through the server.
- Address ownership is global per server: offers must not overlap. Operators who run many sites
  with the same private range must renumber or accept only one site online.
- The server holds trust it did not before: it can ask a client to dial inside its LAN. The
  client's own check (§4) and offer set bound what the server can reach.
- A reverse flow costs one more SSH channel open towards the client, the extra round trip 0007
  accepts.
- `chisel_core::prefix` gains the shared evaluator; the forward VPN and mappings can move onto it.
- No new dependencies; the server stays unprivileged.

## Open questions for review

1. **Hold time.** `--vpn-offer-hold` default `10m`: ownership outlives an offline client. Too
   long, too short, or none? *Recommend 10 minutes*: covers a reboot or a flaky link, short enough
   that a dead site frees its range.
2. **Default-route offers** (`0.0.0.0/0`, `::/0`). v1 refuses them (`invalid`). Needed for "exit
   through a client"? *Recommend refusing in v1*: it is the largest blast radius and needs its own
   loop-avoidance story.
3. **Names through the proxies.** v1 takes IP literals only. Should a name resolve on the
   offering client (a `vpn-udp@D` flow to a resolver there, or a `name.<identity>` form)?
   *Recommend later, as capability version 2*: resolve on the client, never on the server, so
   split-horizon names work.
4. **Who is `@local`.** One reserved source for every app on the server host. Should SOCKS5
   username/password select a named consumer so one proxy can serve differently trusted apps?
   *Recommended no in v1*, then **answered yes, optionally, by crs-wwxa.19** (§5, B-320): without
   `--vpn-offer-consumers` it is still one `@local`; with it, logins select named consumers.
5. **ICMP in a reverse VPN** (ping an offered host). *Recommend a reverse packet channel in
   version 2 of the capability*, behind the same policy.
6. **Per-identity flow limit default** (`--vpn-offer-max-flows`, 1024). *Recommend keeping it*, and
   counting hub flows to the consumer as well so one consumer cannot take the whole limit.
7. **Offer authorisation keyed by prefix, not by site name.** A second identity authorised for
   the same range simply loses the race (§7). *Recommend keeping first-come*, with the load-time
   warning for overlapping `offer` rules across identities.
8. **The policy file format** (`--vpn-policy`, `--vpn-offer-policy`): JSON now, with the compact
   one-line form for flags. *Recommend JSON only in files*, as the identities file is.
