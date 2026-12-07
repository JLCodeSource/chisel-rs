# 0011: Dynamic port mappings at run time, with a server-side allowlist

Status: accepted and implemented (bead crs-10g.7, epic crs-10g): steps 1 to 4, and the Windows named pipe of §8.

Builds on [0004](0004-embedding-api.md) (embedding API), [0005](0005-extension-mode.md)
(`--extended`, the capability offer, `name@domain` wire names, extensions only add),
[0006](0006-client-key-identity.md) (key identities, the identities file, per-identity
permissions), [0007](0007-vpn-mode.md) (VPN, for the shape of an extension's own requests and
channels) and [0010](0010-gui.md) (the GUI, which drives this through the client API and its
local control protocol). Go source references are relative to `upstream/chisel/`; protocol sections (§) refer to
[protocol.md](../protocol.md). Wire names are written `<name>@D`, with the domain still open
(0005 §4).

## Context

A chisel client's remotes are fixed when it connects. They are sent once in `config` (§4.1),
the server binds reverse listeners while handling it (§4.4), and the client binds forward listeners
at start-up. Changing a mapping means restarting the client and dropping every connection. The
maintainer wants mappings added, removed and changed on a running session (crs-10g.7), driven by a
local control surface and later the GUI (crs-10g.8), with deny-by-default server-side allowlisting,
audit logging, clean teardown, and tests for allow, deny and races.

What Go does today, which the design keeps for everything that is not a dynamic mapping:

- **Static remotes are authorised twice.** At `config`, each remote's `UserAddr()` must match the
  user's address regexes (`server/server_handler.go:128-133`, §4.2). Then on every `chisel` channel,
  the destination is re-checked against the live user index (`server_handler.go:168-175`).
- **Reverse listeners are bound per session** during `config` and closed with the session
  (`server_handler.go:183-190`).
- **The exit node trusts the channel's destination string** (§5.3). For a forward remote, the
  *client* chooses where the server dials, limited only by the ACL.

## Decision

### 1. Scope and trust model

- **A mapping** is one remote in chisel's existing syntax (`3000:db:5432`, `R:0.0.0.0:8080:localhost:3000`,
  `/udp`), with a client-chosen id, added to or removed from a live session.
  - Forward mappings listen on the client and dial on the server.
  - Reverse mappings listen on the server and dial on the client.
  - `socks`, `udpsocks` and `stdio` are not mappable in v1: they are not port mappings.
- **The server is the policy authority** for everything that happens on the server: what it binds
  and what it dials. The client is the authority for its own listeners and its local dials.
- **Only key identities** (0006) may use dynamic mappings. Password users keep Go's model: static
  remotes only (§6).
- **Static remotes are untouched.** The ones sent in `config` keep Go's semantics, ACL and log lines.
  Dynamic mappings live beside them and cannot remove or alter them in v1.
- **Everything is deny-by-default and audited.** No permission means no mappings, and every add,
  remove, denial and policy-driven teardown is logged with the identity and key fingerprint (§4).

### 2. Negotiation: the `mappings` capability

- Offered as `"mappings":[1]` in `ChiselRsExtensions.Offer` (0005 §2) by an `--extended` client.
- An `--extended` server accepts it only when:
  - the session was authenticated by key (0006 §4);
  - the identity has a `mappings` permission object (§3);
  - the server was not started with `--no-mappings`.

  Otherwise it leaves `mappings` out of `Accept`.
- The answer carries the identity's limits, so the client and the GUI can show them before trying:
  `"Data":{"mappings":{"Max":10,"Rate":"10/s"}}` (the `Data` envelope proposed in 0006 §6).
- Not agreed: every mapping operation fails locally with `Error::Mapping(NotNegotiated(reason))`. The
  reason is one of:
  - "server did not negotiate mappings (Go chisel, or chisel-rs without --extended)";
  - "mappings need a key identity";
  - "identity has no mappings permission".

  Static remotes keep working (0005 §3).

### 3. The allowlist: a `mappings` field per identity

In 0006's identities file, next to `remotes`:

```json
"alice": {
  "keys": ["ssh-ed25519 AAAA… alice@laptop"],
  "remotes": ["^0.0.0.0:3000$"],
  "mappings": {
    "max": 8,
    "forward": [
      {"to": "10.0.0.0/8",        "ports": "22,443,8000-8099"},
      {"to": "db.internal",       "ports": "5432"},
      {"to": "*.svc.example.com", "ports": "80,443", "proto": "tcp"}
    ],
    "reverse": [
      {"bind": "127.0.0.1", "ports": "20000-20999"},
      {"bind": "0.0.0.0",   "ports": "8080", "proto": "tcp"}
    ]
  }
}
```

Grammar, strict as 0006 requires (an unknown field fails the load):

- **`max`** (required, 1..=256): concurrent dynamic mappings for this identity, across all its
  sessions. Static remotes don't count.
- **`forward`**: the destinations the *server* may dial for this identity's forward mappings.
  - `to` is one of: a CIDR (`10.0.0.0/8`, `fd00::/8`, a single address as `/32` or `/128`); an exact
    host name (`db.internal`); or a host name with one leading `*.` label wildcard (`*.svc.example.com`,
    which matches `a.svc.example.com` but not `svc.example.com`).
  - Not regexes. Regexes over addresses are the unanchored-pattern trap documented in Go's
    `--authfile` help. Ports and prefixes need exact semantics.
- **`reverse`**: the listeners the *server* may bind. `bind` is an exact address (`127.0.0.1`,
  `::1`, `0.0.0.0`, `::`, or a specific interface address); `0.0.0.0` and `::` must be listed
  explicitly to be allowed.
- **`ports`**: comma-separated ports and inclusive ranges, `1..=65535`. Port `0` (pick any) is not
  allowed in v1: the bound port must be predictable to the policy.
- **`proto`**: `tcp`, `udp`, or absent for both.
- **Privileged ports** (< 1024) are allowed only when listed explicitly by number or range; a
  `"ports": "1-65535"` rule still excludes them unless the server runs with
  `--mappings-allow-privileged`. Binding them also needs OS privileges, which the server normally
  lacks anyway.

How a requested mapping is checked:

- **Forward** `local:host:port[/proto]`:
  - The `host:port/proto` must match a `forward` rule.
  - For a CIDR rule given a host name, the server resolves it **once** and checks each address. It
    keeps the allowed ones, in the resolver's order, and dials only those, never the name again;
    it refuses the mapping only when none is allowed. A disallowed address is never reached, a
    dual-stack name (`localhost` answering `::1` before `127.0.0.1`) still works under an IPv4
    rule, and a DNS answer that changes between the check and the dial (rebinding) cannot reach
    an unlisted address.
  - For a host-name rule, the server dials the name as resolved at connection time. That is what the
    operator allowed, and the doc says so.
  - **Internal addresses** (answer to open question 3, crs-t6dx): loopback (`127.0.0.0/8`,
    `::1`), link-local (`169.254.0.0/16`, which holds cloud metadata at `169.254.169.254`, and
    `fe80::/10`) and unspecified (`0.0.0.0`, `::`) addresses, IPv4-mapped ones included, are
    refused unless a CIDR rule names them explicitly: only a rule whose prefix lies wholly
    within one of those blocks reaches them (`127.0.0.1/32`, `127.0.0.0/8`,
    `169.254.169.254`). A broad rule (`0.0.0.0/0`, `::/0`, `169.254.0.0/15`) never does, and a
    host-name rule never does either, whatever the name resolves to. The same holds for the
    NAT64 (`64:ff9b::/96`) and 6to4 (`2002::/16`) forms of those addresses, and for the other
    cloud metadata endpoints (`100.100.100.200`, `192.0.0.192`, `168.63.129.16`,
    `fd00:ec2::254`). An IPv4-mapped destination (`::ffff:a.b.c.d`) is dialled as IPv4, so only
    a rule inside `::ffff:0:0/96` reaches it: `::/0` does not (security review crs-wwxa.8).
    This is the same check
    as a VPN identity's `vpn.allow` (0007), one implementation shared by both
    (`chisel_core::prefix`).
  - The local side is the client's own business.
- **Reverse** `R:bind:port:host:port[/proto]`: the server-side `bind:port/proto` must match a
  `reverse` rule. The client-side destination is the client's own business (it dials locally).

Policy is resolved by identity name from the **live** index (0006 §8). A reload applies to new
mappings at once, and re-checks existing ones (§5).

### 4. Wire

Global requests, all with `want_reply`, JSON payloads (≤ 4 KiB), sent by the client after `mappings`
was agreed. SSH replies to global requests in order, and the server handles a session's mapping
requests one at a time, so each reply reflects all earlier requests on that session.

| Request | Payload | Success reply |
|---|---|---|
| `mapping-add@D` | `{"Id":"web","Remote":"R:127.0.0.1:20080:localhost:3000","Replace":false}` | `{"Id":"web","Bound":"127.0.0.1:20080"}` (reverse) or `{"Id":"web"}` (forward) |
| `mapping-remove@D` | `{"Id":"web","Drain":"0s"}` | `{"Id":"web","Closed":3}`, the number of live connections closed; with a non-zero `Drain`, `{"Id":"web","Closed":0,"Draining":3}` (`Draining` is left out when zero) |
| `mapping-list@D` | `{}` | `{"Mappings":[{"Id":"web","Remote":"…","Conns":2,"Since":"…"}]}` |

- **Failure replies** carry a reason code and text: `{"Code":"denied","Text":"reverse bind 0.0.0.0:8080 not allowed for alice"}`.
  The codes are `denied`, `duplicate`, `not-found`, `limit`, `rate`, `invalid`, `bind-failed` and
  `unsupported`.
- **Ids** are 1-64 characters of `[A-Za-z0-9._-]`, unique per session.
- **`Replace: true`** changes a mapping atomically. The new remote is checked and (for reverse)
  bound first. Only then is the old one torn down and the id switched. If the new one fails, the old
  one stays, and the reply says why.
- **Connections ride a new channel type, `mapping-conn@D`,** with extra data `{"Id":"web"}`.
  - Forward: the client opens it per accepted local connection, and the server dials the mapping's
    **registered** destination.
  - Reverse: the server opens it per accepted connection on the mapping's listener, and the client
    dials its registered local target.
  - The id, not a destination string, names the target, so a peer cannot pick a different
    destination per connection. Teardown can find every connection of a mapping. After the open the
    channel is a byte stream (TCP), or uses `vpn-udp@D`'s `uint16`-length datagram framing for `/udp`
    mappings (0007 §2.3).
  - **UDP** (crs-mpln): a `mapping-conn@D` channel is one *peer's* flow, not one connection.
    The framing has no source address, so each peer (the source of the datagrams on the
    listening socket) gets its own channel, opened at its first datagram, and the datagrams that
    come back on it go to that peer.
    - The entry (the client's local socket of a forward mapping, the server's bound socket of a
      reverse one) keeps a bounded queue per flow and drops when it is full, as 0007 §5 does.
      A flow closes after `CHISEL_UDP_DEADLINE` without a datagram either way, and the next
      datagram from that peer opens another. At most `CHISEL_UDP_MAX_CONNS` flows are open per
      mapping, and a rule's `conns` lowers that further; a datagram for one more is dropped.
    - The exit connects a UDP socket to the registered destination, so only the replies of that
      destination come back. A forward mapping's server connects it to the first allowed address
      of the resolver's answer, since UDP has no failed connect to move on from.
    - The id check, the policy check (for proto `udp`: a rule for `tcp` does not allow it) and
      the re-check on a reload are those of a TCP mapping. A `Replace` that changes the
      protocol binds anew.
- **Why not reuse `config` remotes or the `chisel` channel:** 0005 forbids changing their meaning.
  The `chisel` channel lets the client name any destination its regex ACL allows; a mapping channel
  can only reach what was registered and authorised.

**Audit.** Every request and every policy-driven teardown is logged at info:

```text
session#4: mapping add web R:127.0.0.1:20080:localhost:3000 by alice (SHA256:…): ok, bound 127.0.0.1:20080
session#4: mapping add db 5433:10.9.9.9:5432 by alice (SHA256:…): denied: forward 10.9.9.9:5432 not allowed
session#4: mapping remove web by alice (SHA256:…): ok, 3 connections closed
session#4: mapping web of alice removed by policy reload: reverse bind 127.0.0.1:20080 no longer allowed
```

`--mappings-audit <path>` additionally appends one JSON object per event (time, session, identity,
fingerprint, op, id, remote, result, reason) for machine consumption. The file is opened in append
mode; rotation is left to the operator's tooling.

### 5. Teardown and races

Lesson from crs-lxw (0004's server handle): an operation reports done only after its effects are
real.

- **Remove (and `Replace`):** under the session's mapping lock, the server marks the id gone, so new
  `mapping-conn@D` opens for it fail `prohibited`. Then it:
  1. closes a reverse listener (dropped, not just asked to stop);
  2. closes the mapping's live channels (both sockets closed), or, with a non-zero `Drain`
     (≤ 60s), hands them to a drain that ends the moment they have all ended and closes the rest
     at the deadline;
  3. replies.

  With a zero `Drain`, when the client sees success, nothing listens on the old bind and no old
  connection remains. With a non-zero one the reply comes after step 1 and does not wait: the
  server replies from the session loop, which also carries the draining connections, so a reply
  held back until the drain ended would stop them (crs-5xdo). The reply says how many connections
  are `Draining`; they close by the deadline, and the session ending closes them at once. The id
  and the bind are free from the reply on, so the mapping can be added again while its old
  connections drain. The
  client does the same for forward mappings: close the local listener, let the live connections
  drain up to `Drain`, close the rest, then report.
- **A new connection racing a remove:** the id check and the connection registration happen under
  the same lock as the removal, so a connection either is registered before the removal (and gets
  closed by it), or is refused.
- **Add with a bind that is taken:** the reply is `bind-failed` with the OS error, and nothing is
  registered.
- **Policy reload:** after a successful reload of the identities file, every live mapping is
  re-checked against the new policy, and any that are no longer allowed are torn down as above.
  - The client is not told directly: it learns on its next `mapping-list@D` or on connection refusal.
    v1 has no server-to-client notifications. The client's API reports such mappings as
    `Failed(reason)` after a periodic `mapping-list@D` (every 30 s while any mapping exists).
  - Revocation of the key closes the session (0006 §5), which tears everything down.
- **Session end:** all of the session's mappings are torn down with it, server side and client side.

### 6. Password users

Password users (the Go-compatible authfile, `--auth`) do **not** get dynamic mappings. This follows
0006 §8 ("extension features are granted to key identities only"):

- Their ACL is Go's regex list over `UserAddr` strings. It has no notion of bind addresses, port
  ranges or limits, and widening it would change Go's semantics.
- A password is shared and often scripted. Run-time control of server listeners is a stronger power
  than a fixed set of remotes, and it should come with a per-device credential that can be revoked
  without touching others.
- Audit needs a stable principal: a key fingerprint, not a password.

A password session that offers `mappings` gets it left out of the answer, and the client reports
"mappings need a key identity". If operators ask for it, a later version could allow a password user
an explicit `mappings` object in a separate file; the capability version would not change.

### 7. Limits and abuse protection

- **Per identity:** `max` concurrent mappings across all its sessions (§3).
- **Per server:** `--mappings-max <n>` (default 1024) total dynamic mappings. Adds beyond it fail
  `limit`.
- **Rate:** a token bucket per identity for `mapping-add@D` and `mapping-remove@D` (default 10/s,
  burst 20, overridable by `"rate"` in the identity's `mappings`). Excess requests fail `rate`
  without doing work. `mapping-list@D` has its own looser bucket (2/s).
- **Per mapping:** connections are capped by the existing per-session limits plus an optional
  `"conns"` per rule (default unlimited, like static remotes).
- **Request hygiene:** payload ≤ 4 KiB, `Id` and `Remote` validated before any lookup, and at most
  one request in flight per session (SSH ordering, §4). A flood cannot queue unbounded work.
- **Failure logging** is rate-limited per session (one line per second, then a summary), so a
  misbehaving client cannot flood the log. The audit file still records every event.

### 8. Client control surface

**Embedding API** (additive, 0004 §2; requires `extended` and an `identity`, 0006 §7). It builds on
0010 §5's `Client::mappings() -> Vec<MappingStats>`, which lists static and dynamic mappings with
their counters. This design adds the dynamic operations and the fields they need:

```rust
pub struct Mapping { pub id: String, pub remote: String, /* non_exhaustive */ }

// added to 0010's MappingStats (non_exhaustive): `id: Option<String>` (None for static remotes),
// and a state that can be `Failed(reason)` with the server's refusal text.

impl Client {
    pub async fn add_mapping(&self, m: Mapping) -> Result<MappingStats, Error>;
    pub async fn replace_mapping(&self, m: Mapping) -> Result<MappingStats, Error>;
    pub async fn remove_mapping(&self, id: &str, drain: Duration) -> Result<usize, Error>;
    pub fn mappings_negotiated(&self) -> Option<MappingLimits>; // None: not agreed (show 0010's "reconnect" path)
}
```

`Error` gains `Error::Mapping(MappingError)` (non-exhaustive), with `NotNegotiated(String)`,
`Denied(String)`, `Duplicate`, `NotFound`, `Limit`, `RateLimited`, `Invalid(String)`,
`BindFailed(String)`. That's additive under 0004's `#[non_exhaustive]`. Against a server without
`mappings`, 0010 §5 already specifies the GUI's fallback: a mapping change reconnects with the new
remote list, after telling the user.

**Local control socket** (CLI): `chisel client --extended --identity … --control <path>` serves the
same operations as newline-delimited JSON on a Unix socket (Windows: a named pipe).
- The socket is created with mode `0600` in a directory the user owns, and every connection's peer
  credentials are checked against the client's own user, as 0010 §3 requires for its local IPC.
  There is no TCP control port: a local TCP port would let any local user reconfigure the tunnel.
- The operations use 0010's control-API names and JSON shapes (`mapping.add`, `mapping.remove`,
  `mapping.list`), so the GUI can drive a CLI client and a daemon the same way.
- `chisel mapping --control <path> add web R:127.0.0.1:20080:localhost:3000` (and `remove`, `list`)
  is a thin client for it.
- **Implemented shapes** (crs-10g.7 step 4; 0010 left them open). A request is one JSON line:
  `{"cmd":"mapping.add","id":…,"remote":…,"replace":false}`, `{"cmd":"mapping.remove","id":…,
  "drain":"0s"}` or `{"cmd":"mapping.list"}`. A reply is one line: `{"ok":true,"mapping":{…}}`,
  `{"ok":true,"closed":n}` or `{"ok":true,"mappings":[…]}`, where a mapping is `{"id","remote",
  "state":"active"|"failed","reason"?,"bound"?}`; or `{"ok":false,"error":{"code","text"}}` with the
  wire's refusal codes, plus `not-negotiated`, `connection` and `bad-request`. A client with
  `--control` needs no static remote. Unix only; no Windows pipe yet.
- The GUI (crs-10g.8, 0010) either embeds the engine and calls the API, or talks to an engine host
  over its local IPC. Both paths share one implementation.

### 9. Persistence across reconnects

- **The client keeps the desired set.** Mappings belong to the client process, not to an SSH session.
  On every reconnect, after `config` and negotiation, the client re-adds each one in order.
  - Forward listeners stay bound across the outage, like static remotes, whose connections wait for
    the tunnel (`SSH_WAIT`).
  - Reverse ones are re-requested.
- **A re-add that is denied** (policy changed meanwhile) marks that mapping `Failed(reason)` and logs
  it; the others still come up. Failed mappings are not retried automatically until the next
  reconnect or an explicit re-add, so a revoked permission doesn't produce a loop of denials.
- **The server persists nothing.** Its state is per session, so a server restart or failover simply
  receives the re-adds.
- **Across client restarts**, v1 persists nothing either: the embedder or the GUI owns that
  configuration. A `--mappings-file` that the CLI loads at start-up and rewrites on change is a
  possible follow-on.

### 10. Test plan

The parity suite is untouched, and passes in the 0005 `EXTENDED=1` lane with mappings compiled in.

- **Unit tests:**
  - the `mappings` grammar (each field, unknown-field and range errors, privileged ports, wildcard
    labels, CIDR versus name);
  - policy matching, including resolve-then-check;
  - id and payload validation;
  - the token bucket;
  - the `Replace` state machine;
  - the reload re-check.
- **In process** (embedded server and client, no privileges):
  - add, list and remove for forward and reverse, TCP and UDP;
  - each denial code;
  - `Replace` success and rollback;
  - **teardown is real**: after `remove_mapping` returns, a blocking `std::net` connect to the old
    reverse bind fails and every live connection has seen EOF or reset. That's the crs-lxw lesson,
    checked without yielding to the runtime;
  - **races**: a connection opened concurrently with a remove is either closed or refused, never
    leaked (looped, multi-threaded runtime);
  - a policy reload tears down a mapping that is no longer allowed;
  - a reconnect re-adds everything, and marks a newly denied one `Failed`;
  - limits and rate refusals.
- **Extension suite (`conformance/ext/`, 0005 §6):**
  - rust-rust `TestExtMappings…` through the CLI control socket: add and remove a reverse mapping
    and reach it; add a forward mapping and reach a test server; deny an unlisted bind and an
    unlisted destination; audit file contents; a password user refused with the stated reason.
  - go-rust and rust-go `TestExtMappingsFallback…`: against a Go peer every mapping operation fails
    `NotNegotiated` with the named reason, static remotes still work, and no `mapping-*@D` request
    or channel reaches the Go side.

## Consequences

- Run-time reconfiguration without reconnecting, without weakening Go's static-remote model, and
  with a server-side allowlist that is stricter than the regex ACL (exact binds, port ranges, CIDRs).
- Key identities become the unit for run-time power. Password users keep exactly Go's behaviour.
- One more file section (`mappings`), four wire names, one control socket.
- The server can't push changes to the client in v1. Policy-driven removals are seen on the client's
  next list or connection.

## Open questions for review

1. The `@D` domain (0005).
2. Should port `0` (server picks a free port within an allowed range) be allowed for reverse
   mappings? It's convenient for ad hoc sharing, but the bound port then comes from the server, and
   policy only checks the range.
   *Answered:* no. A mapping's ports run from 1 to 65535 (`crates/core/src/mappings.rs` rejects
   anything else), so the port a policy checked is the port that gets bound, not one the server
   chose afterwards. A client that wants a free port picks one itself.
3. Should host-name forward rules also resolve and check against a deny list (for example cloud
   metadata `169.254.169.254`, loopback)? This design leaves name rules dialled by name, and
   recommends CIDR rules wherever an address is known.
   *Answered:* loopback, link-local and unspecified addresses are refused unless a CIDR rule
   names them explicitly, for name rules and broad CIDR rules alike (§3, "Internal addresses").
4. A server-to-client notification (`mapping-changed@D`) instead of the 30 s list poll: worth a
   capability version 2?
5. Should `--control` accept a TCP address guarded by a token, for platforms without Unix sockets?
   This design says no.
   *Answered:* no. The control socket is Unix only, `0600` and checked against the peer's user
   (§8). A local TCP port would let any local user reconfigure the tunnel, and the socket's own
   permissions are the guard. On Windows the named pipe of §8 is the plan.
   Neither is merged yet: the CLI has no `--control`, and the embedding API is the surface for
   now.
6. How do host-name forward rules dial, and in what order? *Answered:* a name under a CIDR rule
   is resolved once, through the server's resolver, only its allowed addresses are kept, in the
   resolver's order, and only those are dialled, never the name again (§3). Merged in
   `crates/server/src/mappings.rs`; the loopback and link-local rule is answer 3 (crs-t6dx).

## Implementation order (after acceptance)

1. The `mappings` grammar in the identities file, policy matching and the audit writer (server).
2. `mappings` capability, `mapping-add/remove/list@D` and `mapping-conn@D`, server side, with
   teardown and limits; in-process tests with a raw test client.
3. The client side: the embedding API, reconnect re-adds, and the periodic list.
4. `--control` and `chisel mapping`; the ext suite; behaviour.md extension rows.
5. The GUI integration is crs-10g.8's.
