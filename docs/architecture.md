# Architecture

How chisel-rs is put together, for someone who has to change it. It links to the decision records
([index](decisions/README.md)), the wire protocol ([protocol.md](protocol.md)) and the behaviour table
([behaviour.md](behaviour.md)) instead of repeating them. Go source references are relative to
`upstream/chisel/`. Features marked **extension** exist only with `--extended` ([0005](decisions/0005-extension-mode.md));
without it chisel-rs is wire-compatible with Go chisel and does nothing else.

## 1. Crates

```mermaid
flowchart TD
  cli["chisel-rs<br/>(crates/cli)<br/>lib chisel_rs + bin chisel"] --> server["chisel-rs-server"]
  cli --> client["chisel-rs-client"]
  server --> tunnel["chisel-rs-tunnel"]
  client --> tunnel
  server --> core["chisel-rs-core"]
  client --> core
  tunnel --> core
  server --> russh["chisel-rs-russh<br/>(vendor/russh)"]
  client --> russh
  tunnel --> russh
```

| Crate | Owns |
|---|---|
| `chisel-rs-core` | The types both sides share and no I/O of their own: the build version, the `config` JSON and the extension negotiation (`extensions`), remotes, users and the identities file, keys and fingerprints, TLS settings, durations and keepalive, the shared policy check (`prefix`), the VPN and mappings wire types (`vpn`, `mappings`), logging, pid files, signals. |
| `chisel-rs-tunnel` | The plumbing a session runs on: the WebSocket-as-byte-stream adapter (`ws`), SSH channel handling, TCP and UDP forwarding with chisel's UDP framing, SOCKS5 including UDP (`socks*`), listeners, stats, and the VPN packet and ICMP helpers. |
| `chisel-rs-server` | `Server`: HTTP and WebSocket upgrade, the SSH server session (`session`), users and identities with live reload, ACME, the reverse-remote listeners, and the server halves of the extensions (`vpn`, `icmp`, `mappings`). |
| `chisel-rs-client` | `Client`: connect, retry and keepalive loops, the SSH client session, local and reverse remotes, proxy support, identity auth, and the client halves of the extensions (`vpn`, `mappings`, chains in `connect`). |
| `chisel-rs` (`crates/cli`) | The library `chisel_rs`, which re-exports `server`, `client` and `log` from the crates above (the embedding API, [0004](decisions/0004-embedding-api.md)), and the `chisel` binary: argument parsing, help, the `server` and `client` commands, `--chain`. |
| `chisel-rs-russh` (`vendor/russh`) | The one SSH implementation ([0001](decisions/0001-ssh-library.md)), a patched russh; every patch is listed with its test in `vendor/russh/CHISEL_PATCHES.md`. |
| `chisel-test-keys` | Fixed test keys for the test suites. Not published. |

`chisel_rs::client` and `chisel_rs::server` are the supported API; the crates under them have no
stability promise. The conformance suite (`conformance/`) drives only binaries, so it constrains
behaviour, not crate boundaries ([behaviour.md](behaviour.md)).

## 2. The life of a session

The layers are fixed by Go chisel ([protocol.md](protocol.md) §1):

```mermaid
sequenceDiagram
  participant C as client
  participant S as server
  C->>S: HTTP Upgrade (TLS optional), subprotocol chisel-v3
  S-->>C: 101, WebSocket (binary messages = a byte stream)
  C->>S: SSH handshake, auth: password, or a key (extension)
  C->>S: global request "config": version, remotes, extension offer
  S-->>C: reply: ok, or a refusal; extension answer inside the reply
  Note over C,S: each side builds its tunnel; the agreed extensions are now fixed
  loop per connection or flow
    C->>S: open channel "chisel" (destination), or an extension channel
    S-->>C: accept, or reject with the dial error
  end
```

1. **WebSocket.** The client dials `ws://` or `wss://` and upgrades; `chisel-rs-tunnel`'s `WsStream`
   turns binary messages into a byte stream ([protocol.md](protocol.md) §2). Non-chisel requests
   reach the server's HTTP surface (health, version, reverse proxy, `--backend`) ([behaviour.md](behaviour.md)).
2. **SSH.** SSH runs on that stream ([protocol.md](protocol.md) §3). The host key's fingerprint is
   what the client pins. Password users are Go's; key identities are an extension (§5).
3. **`config`.** The first request must be `config`, carrying the client's remotes ([protocol.md](protocol.md) §4;
   server side `crates/server/src/session.rs`, `handle_config`). The server checks the users' ACL,
   sets up reverse listeners and replies.
4. **Extension negotiation.** With `--extended`, the client puts an offer under the `ChiselRsExtensions`
   key of the same `config` JSON and the server answers in the reply, so both sides know the agreed
   capabilities before any extension traffic. A Go peer ignores the key ([0005](decisions/0005-extension-mode.md) §2).
5. **Channels.** Each forwarded connection is a `chisel` channel whose extra data is the destination;
   the server dials, accepts or rejects ([protocol.md](protocol.md) §5). Extensions open channels or send
   requests of their own, named `name@domain` (§4).

## 3. Plain tunnels and SOCKS

Local remotes (`L`) listen on the client and forward through the server; reverse remotes (`R`) listen
on the server and forward through the client; `socks` remotes run a SOCKS5 server at the exit end
([protocol.md](protocol.md) §5 and §7). TCP is a byte pipe over one SSH channel; UDP is framed with Go's
gob format ([protocol.md](protocol.md) §6), and `udpsocks` carries SOCKS5 `UDP ASSOCIATE`.

```mermaid
flowchart LR
  app --> L["client listener<br/>(local remote)"] -- "chisel channel" --> S[server]
  S -- "dial" --> dest
  rapp[remote app] --> RL["server listener<br/>(R: remote)"] -- "chisel channel" --> C[client]
  C -- "dial" --> rdest
```

The forwarding code is in `chisel-rs-tunnel` (`tcp`, `udp`, `socks*`, `listen`); both crates reuse it.
Behaviour: [behaviour.md](behaviour.md) §7 and §8. Everything in this section is Go-compatible and
needs no flag.

## 4. Extension mode and the runtime domain

[0005](decisions/0005-extension-mode.md). `--extended` is a switch that must be set on both sides for
anything below to happen; an extension flag without it is a usage error. Negotiation is the
`config` exchange above (`chisel_core::extensions`): each side lists capabilities with versions, the
server answers with the intersection, and an unagreed capability is never used. Extensions only add:
they never change what an existing message means.

Names on the wire are `name@<domain>`, and the **domain is a runtime setting**
(`--extension-domain`), never a constant: both sides must be given the same one, and no code or doc
hardcodes it. The test suite for extensions lives in `conformance/ext/` and runs only where a chisel-rs
peer is involved; the Go-compatible suite is untouched ([0005](decisions/0005-extension-mode.md) §5, §6).

## 5. Client keys and identities

[0006](decisions/0006-client-key-identity.md), guide [client-keys.md](client-keys.md), behaviour rows B-186
and B-189. A client signs in with `--identity` (an unencrypted ed25519 key); the server's `--identities`
file lists keys per named identity, each with its own permissions. The `identity` capability is agreed in
`config`, and a key session that does not agree it is refused. The file is live: a reload applies to new
channels and closes the sessions of a revoked key.

```mermaid
flowchart LR
  key["--identity key"] --> auth["SSH publickey auth"] --> idx["identities index<br/>(live, by name)"]
  idx --> remotes["remotes: Go-style ACL"]
  idx --> vpn["vpn: allow, addresses, offer, reach"]
  idx --> maps["mappings: allowlist"]
```

An identity is the **unit of authorisation** for every extension, deny by default; password users keep
Go's model and get no extension feature ([0006](decisions/0006-client-key-identity.md) §8, which links where each field is defined).
Code: `chisel_core::identities`, `crates/server/src/identities.rs`, `crates/client/src/identity.rs`.

## 6. One-command chains

[0012](decisions/0012-one-command-chains.md), guide [chaining.md](chaining.md), rows B-187 and B-188.
`chisel client --extended --chain hop1,hop2 …` replaces one client process per hop. Each hop is an ordinary
chisel client session whose WebSocket and SSH run **inside a `chisel` channel of the hop before it**, so
every server, Go included, sees a plain client; a jump hop's destination is `stdio:<next host:port>`, checked
against that user's ACL like any other.

```mermaid
flowchart LR
  c[client] -- "session 1" --> h1[hop 1]
  h1 -- "chisel channel: session 2 inside" --> h2[hop 2]
  h2 -- "chisel channel: session 3 inside" --> s[server]
```

Code: `crates/client/src/connect.rs` (the hop loops), `crates/cli/src/cmd/chain.rs` (list and file parsing).
It needs `--extended` only to gate the flag; nothing is negotiated.

## 7. Dynamic mappings

[0011](decisions/0011-dynamic-mappings.md), **in progress** (epic crs-10g, crs-10g.7). A client adds and
removes forward and reverse mappings in a running session, within a per-identity `mappings` allowlist
(`max`, `forward` and `reverse` rules, ports and protocols). The capability is `mappings`; requests are
`mapping-add`, `mapping-remove` and `mapping-list`, and each accepted mapping's connections arrive as
`mapping-conn` channels, all with `@domain` names.

```mermaid
flowchart LR
  user["app or CLI (later)"] --> cl["client mappings API"] -- "mapping-add@D" --> sv["server hub<br/>per-session table + limits"]
  sv -- "policy: identity allowlist,<br/>internal-address rule" --> ok{allowed?}
  ok -- yes --> listener["listener or dial"]
  ok -- no --> refuse["refused with a reason"]
```

Code: `chisel_core::mappings` (wire), `crates/server/src/mappings.rs` and `mappings/hub.rs` (the server-wide hub),
`crates/client/src/mappings.rs`. The run-time control surface (`--control`, `chisel mapping`) is still to do.

## 8. The forward VPN

[0007](decisions/0007-vpn-mode.md), rows B-190 to B-198. A client reaches destinations **through** the
server, as **flows, not packets**: the TCP and UDP of a VPN are terminated on the client and carried one
SSH channel per flow, so there is no TCP-over-TCP, and the server needs no privileges.

```mermaid
flowchart LR
  subgraph client
    apps --> socks["SOCKS5 / HTTP<br/>userspace mode"] --> flows
    apps --> dev["packet device (TUN)"] --> engine["smoltcp engine<br/>(feature vpn)"] --> flows
    dev -. "ICMP" .-> pkt
  end
  flows["vpn-tcp@D / vpn-udp@D<br/>one channel per flow"] --> fwd
  pkt["vpn-packets@D"] --> icmp
  subgraph server
    fwd["egress forwarder<br/>connect(), UDP sockets"]
    icmp["unprivileged ICMP sockets"]
    pool["address pool +<br/>per-identity policy"]
  end
  fwd --> dest
  icmp --> dest
  pool -. "vpn-setup@D grants" .-> client
```

- **Setup.** After `config` agrees `vpn`, the client sends `vpn-setup@D`; the server answers with addresses
  (derived per identity from the **pool**, a `/16` and a `/48` drawn from the server's host key), routes (the
  request intersected with the identity's `vpn.allow`), MTU and resolvers.
- **Userspace mode** (built): SOCKS5 and HTTP `CONNECT` proxies on the client open flows directly; no device,
  no stack. `crates/client/src/vpn/{socks,http,dns}.rs`.
- **Packet-device engine** (built, behind the `vpn` cargo feature): smoltcp terminates a TUN's TCP and UDP and
  turns each into a flow. `crates/client/src/vpn/engine.rs`. The platform adapters that obtain a TUN are
  not built yet (crs-10g.4, .5, .14 to .16).
- **Server forwarder** (built): `connect()` for TCP, a connected UDP socket per flow, unprivileged ICMP echo.
  `crates/server/src/session.rs`, `vpn.rs`, `icmp.rs`; the pool and addresses in `chisel_core::vpn::pool`.
- **Policy.** Every flow open is checked against the identity's `allow` entries (prefix, ports, protocol),
  after the internal-address rule (§10).

## 9. The reverse VPN (in progress)

[0013](decisions/0013-reverse-vpn.md), **design merged; implementation beads crs-10g.21 to .26**. The mirror
image of §8: a client **offers** a network of its own (`--vpn-offer 192.168.1.0/24`), and the server side
reaches it. It reuses the same flows (`vpn-tcp@D`, `vpn-udp@D`), now opened **server to client**, and the
same forwarder, now running on the client. The server must authorise the offer too.

```mermaid
flowchart LR
  app["app on the server host"] --> proxy["server SOCKS5 / HTTP"] --> route
  other["another VPN client"] -- "vpn-tcp@D" --> route
  route{"owned offer<br/>contains the destination?"} -- yes --> flow["vpn-tcp@D / vpn-udp@D<br/>server to client"] --> fwd["client egress forwarder<br/>(same checks, same code)"] --> lan["client's LAN"]
  route -- "no (VPN client only)" --> egress["server egress, forward VPN"]
```

Offers are claimed per prefix, first come first owned, never overlapping; an offline owner's flows fail at
once and never fall back to the server's egress. The client re-checks every incoming flow. Nothing here is
built yet; the design is the reference.

## 10. The shared policy model

One idea, in several places. [0011](decisions/0011-dynamic-mappings.md) §3 and [0007](decisions/0007-vpn-mode.md) §7
share `chisel_core::prefix`:

- **Rules are exact, not regexes**: a CIDR (or a host name, for mappings), ports and a protocol. Go's
  `--authfile` patterns remain, for plain channels only.
- **The internal-address rule** (crs-t6dx): loopback, link-local (cloud metadata), unspecified and mapped
  addresses are refused unless a rule's prefix lies wholly inside that block, so no broad rule or host name
  reaches them. B-191.
- **Ports and protocol limits** (crs-0q7l) are part of a rule. B-197, B-198.
- **Deny by default, live by identity name**: policy is looked up in the current identities index per
  flow; a reload applies to new flows and a revoked key closes its sessions.

[0013](decisions/0013-reverse-vpn.md) §10 extends this with allow and deny lists on both sides, with
wildcards, deny winning; the move of the forward VPN and mappings onto one evaluator is crs-10g.26.

```mermaid
flowchart LR
  req[flow or mapping request] --> int{internal address?}
  int -- "not named by a rule" --> deny1[refuse]
  int -- ok --> d{deny list matches?}
  d -- yes --> deny2[refuse]
  d -- no --> a{allow rule matches<br/>prefix, port, protocol?}
  a -- no --> deny3[refuse]
  a -- yes --> go[allow]
```

The deny step is 0013's addition, not built yet; today's check is the internal-address rule then the allow match.

## 11. Not built

[0008](decisions/0008-quic-data-path.md) (QUIC data path), [0009](decisions/0009-masque.md) (MASQUE) and
[0010](decisions/0010-gui.md) (GUI) are proposals only. Their status is in the [index](decisions/README.md).
