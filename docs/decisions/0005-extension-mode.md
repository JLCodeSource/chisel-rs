# 0005: Opt-in extension mode and capability negotiation (v0.3)

Status: accepted and implemented (bead crs-10g.1, epic crs-10g). The maintainer chose `--extended` (open
question 1), a runtime wire-name domain (question 2, §4), and the design's defaults for
questions 3 and 4.

Go source references are relative to `upstream/chisel/`; protocol sections (§) refer to
[protocol.md](../protocol.md).

## Context

From v0.3 chisel-rs may do things Go chisel cannot (epic crs-10g): client ed25519 identity
(crs-10g.6), VPN over the SSH session (crs-10g.2), runtime port mappings (crs-10g.7), a QUIC data
path (crs-10g.10), HTTP/3 MASQUE (crs-10g.13). The maintainer's rules for all of them:

1. The default stays 100% wire- and behaviour-compatible with Go chisel. The four-combo
   conformance ratchet does not change.
2. Extensions are opt-in, and negotiated so that **a chisel-rs peer never sends extension
   traffic to a Go peer**.
3. Each extension has its own tests, outside the four-combo parity suite.

This decision is the one switch and the one negotiation that every extension builds on. It has
to work with what Go peers do with things they do not expect:

| Go peer receives… | Go does | Cite |
|---|---|---|
| A WebSocket upgrade whose `Sec-WebSocket-Protocol` is not exactly `chisel-v3` (for example `chisel-v3, chisel-rs-ext-v1`) | Not a chisel session. Logs `ignored client connection using protocol …` and falls through to `--backend` (the request is proxied there) or a 404. | `server/server_handler.go:21-31`, §2.3 |
| Unknown HTTP request headers on the upgrade | Ignores them. | gorilla upgrader (dep) |
| Unknown keys in the `config` JSON | Ignores them (`json.Unmarshal`, keys matched case-insensitively). | `share/settings/config.go:13-20`, §4.1 |
| A first global request that is not `config` | Replies failure `expecting config request`; the session never configures. | `server/server_handler.go:105-108` |
| An unknown global request after `config` | Ignores it **without a reply** (logs at debug), so a `want_reply` sender waits forever. | `share/tunnel/tunnel_out_ssh.go:18-27`, §8 |
| A `config` **success** reply with a non-empty payload (Go client) | Treats it as an error: the check is `len(configerr) > 0`, not the success flag. | `client/client_connect.go:135-137`, §4.3 |
| An unknown SSH channel type | Rejects the channel (`UnknownChannelType`). | x/crypto (dep) |
| Public-key auth (Go server) | Not offered: the server only has a `PasswordCallback`, so the method is refused and `password` listed. | `server/server.go:118`, §3.2 |

chisel-rs today mirrors Go on all of these. The exception is an unknown global request after
`config`: the chisel-rs server replies with an empty failure (`crates/server/src/session.rs`,
`global_request_unknown`) instead of not replying. No Go peer sends one, so the parity suite
cannot see the difference. It does matter for the comparison below.

## Decision

### 1. The flag: `--extended`

`chisel server --extended` and `chisel client --extended`, plus `extended: bool` in the
embedding `Config` structs (§7). Without it, chisel-rs is Go chisel, byte for byte.

**Recommendation: `--extended`, not `--non-compatible`.**

- **Accuracy.** With negotiation (§2), an extended peer stays compatible with Go peers: it falls
  back to plain chisel. `--non-compatible` promises a break that does not happen, and would scare
  operators off the flag for no reason.
- **It names the feature, not a side effect.** It reads naturally in config and code
  (`extended = true`). `non_compatible = false` is a double negative.
- **Room to grow.** If per-extension selection is ever needed, `--extended` can take a list
  later without being renamed. Until then each extension has its own feature flags (for example
  the client's `--key` for identity), and those flags are valid only together with `--extended`:
  using one without it is a parse error that names `--extended`. Enabling an extension is
  therefore always two explicit decisions: extension mode, then the feature.

`--non-compatible` was the maintainer's suggestion; this is a recommendation for them to
confirm. Considered and not preferred: `--extensions` (fine, but plural suggests a list today),
`--ext` (terse), `--rs` (names the implementation, not the behaviour).

There is no `CHISEL_EXTENDED` environment variable to start with. Opting in should be visible
on the command line or in the embedder's code. One can be added later if deployments ask for it.

**Help text.** `--extended` and every extension flag appear in `--help` in a separate block,
`chisel-rs extensions:`, after all of Go's text. The Go part of the help stays byte-identical, as
a prefix. The parity help tests (`TestCommandHelp*`, B-004/B-005) check for contained text, so
they keep passing. behaviour.md B-005 gets a note about the extra block.

### 2. Negotiation: a capability exchange inside the `config` handshake

**The client offers; the server answers in the `config` reply. Extensions are on only if both
sides opted in and agreed on a version.**

The client (`--extended`) adds one top-level key to the `config` JSON it already sends (§4.1):

```json
{"Version":"0.3.0","Remotes":[...],"ChiselRsExtensions":{"V":1,"Offer":{"identity":[1],"vpn":[1,2]}}}
```

The server (`--extended`) answers in the `config` **success** reply payload, and **only when the
request carried an offer**:

```json
{"ChiselRsExtensions":{"V":1,"Accept":{"vpn":2},"Domain":"example.org"}}
```

(`Domain` only when the server has one, §4.)

The answer may also carry `Data`: per-extension data, keyed by capability name, for an
extension that needs to tell the client what the server decided (decision 0006 §6, for example
`"Data":{"identity":{"Name":"alice","Key":"SHA256:…"}}`). Each extension defines its own object.
A client keeps `Data` only for the extensions it implements and that were agreed, and ignores it
for any other name; a `Data` that is not an object makes the answer malformed. The server leaves
`Data` out when it is empty.

All the cases:

| Client | Server | On the wire | Result |
|---|---|---|---|
| plain (Go or chisel-rs) | any | unchanged `config`, empty success | plain chisel |
| `--extended` | Go | offer key, which Go ignores; empty success | client sees no answer, so plain chisel |
| `--extended` | chisel-rs, plain | offer key, ignored like Go does (serde without `deny_unknown_fields`); empty success | plain chisel |
| `--extended` | chisel-rs `--extended` | offer, then `Accept` payload | the accepted extensions, each at one version |
| plain | chisel-rs `--extended` | unchanged `config`; the server sees no offer, so replies with **no payload** | plain chisel |

Why this mechanism:

- **Fail-safe in every combination.** A Go server never sees anything it acts on. A Go client
  never gets a payload, because the server answers only an offer, and a Go client never sends one.
  That matters because a payload would break a Go client (`len(configerr) > 0`).
- **Inside SSH.** The exchange happens after key exchange and authentication. It is encrypted, and
  as trustworthy as the host-key check (`--fingerprint`). A proxy cannot strip the offer to force a
  downgrade, inject one, or learn that extension mode is in use.
- **No extra round trip, and no timeouts.** It rides the request/reply the client already waits
  for. Silence (an empty success) is an unambiguous "no".
- **One place.** Both sides know the full agreed set before any tunnel traffic starts, so every
  extension can rely on it.

**Rules for the offer.**
- The key is `ChiselRsExtensions`, namespaced so that a future Go `Config` field cannot collide
  with it. Go matches keys case-insensitively, so a short generic name like `Ext` would be at risk.
- `V` versions the envelope itself.
- Extension data never goes inside `Remotes`. A Go server would decode extra entries as ordinary
  remotes and run its access checks on them (§4.2). New kinds of tunnel (a VPN, dynamic
  mappings) are described inside the extension object, or opened later on their own channels.

**Rules for the answer.**
- A client that did not send an offer keeps Go's semantics exactly: a non-empty reply payload is
  an error.
- A client that did send an offer reads the payload as the answer. If the payload is empty, the
  server is not extended. If it is malformed, the client logs a warning and uses plain mode: a
  buggy peer must never be able to switch on half of an extension.
- A failure reply (`access to … denied`, and so on) is unchanged, whether or not there was an
  offer.

**Alternatives considered**

- **A. An extra WebSocket subprotocol next to `chisel-v3`** (the bead's first idea). Rejected.
  Go's server compares the header as a raw string (`server_handler.go:24`), so
  `chisel-v3, chisel-rs-ext-v1` is *not* a chisel session to Go. The upgrade falls through to
  `--backend` (it is proxied to an unrelated service, headers included) or a 404, and is logged as
  an ignored client. A client could retry without the extension subprotocol, but that costs a
  round trip, a confusing server log line, and a possible request leaked to the backend on every
  connection to a Go server. Offering *only* an extension subprotocol has the same problems.
- **A'. A custom HTTP header on the upgrade, echoed by the server.** Safe with Go, which ignores
  unknown headers. Rejected as the negotiation channel because it is outside SSH, so chisel
  itself neither encrypts nor authenticates it. Over plain `ws://`, or through a
  TLS-terminating proxy, it can be stripped (a silent downgrade) or injected. It also tells every intermediary that the peer is chisel-rs in
  extension mode, and some proxies drop unknown headers. It might come back later only as a hint
  for something that must happen before SSH, if any extension ever needs that. None of the
  current children does.
- **C. SSH global requests** (for example `extensions@…`). Rejected as the negotiation channel.
  - Before `config`, the Go server answers anything else with `expecting config request`, and
    the session never configures.
  - After `config`, Go never replies to an unknown request (`tunnel_out_ssh.go:23-24`). The
    sender would need a timeout to decide "this is Go", which adds delay on every connection to a
    Go server and fails ambiguously under load.
  - The chisel-rs server replies with a failure where Go stays silent, so the same probe would
    behave differently against the two plain servers.

  Global requests and channel types *are* the right carrier for an extension's own traffic
  **after** negotiation (§4).
- **Changing the SSH version string** (`SSH-chisel-v3-client …` plus a comment). Go only checks
  the `SSH-` prefix, so a comment would be tolerated. But the string is hashed into the key
  exchange, and the server sends its own string at the same time, without seeing the client's
  first. So it cannot carry an answer. Rejected.

**Authentication-time extensions.** Client identity (crs-10g.6) has to act *before* `config`.
It does not need the capability exchange: SSH already negotiates auth methods.
- An `--extended` client with `--key` tries `publickey` first. A server that does not offer it
  (Go always; chisel-rs without `--extended`) refuses it and lists `password`. The client then
  uses `--auth` if it has one, or fails with a clear message ("server does not accept client keys:
  Go chisel, or chisel-rs without --extended").
- A chisel-rs server offers `publickey` only with `--extended`.
- Without the flags, neither side changes what it sends.

After auth the client still offers `identity` in `config`, so the server can confirm it, and so
the extension's version is negotiated like any other. crs-10g.6.1 designs the details.

### 3. Detecting the peer, and what is logged

By design, a Go peer and a chisel-rs peer without `--extended` cannot be told apart. That is
the compatibility guarantee. So the logs say "Go chisel, or chisel-rs without `--extended`", and
never guess from the informational `Version` string (§4.2 step 4).

Client with `--extended`, once per connection, at info:

- `Extensions: vpn/2, identity/1`. Agreed.
- `Server did not negotiate extensions (Go chisel, or chisel-rs without --extended): compatible
  mode`. Empty answer.
- `Server accepted no extensions: compatible mode`. An extended server that declined everything,
  for example by policy.
- `Ignoring malformed extension reply: compatible mode` (warning).

If a client feature needs an extension that was not agreed (a VPN remote, `--key` without a
password to fall back on), the client fails **that feature** with an error that names the
missing extension and says why. It never sends the feature's traffic anyway. Plain remotes in the
same session keep working. Whether a missing required extension should stop the client entirely
is each extension's decision, stated in its own design.

Server with `--extended`, per session:

- info: `session#N: extensions vpn/2` when something was agreed;
- debug: `session#N: compatible mode (client did not offer extensions)`. A public server sees
  mostly Go clients, and an info line for each would be noise;
- info: refused extension traffic from a session that did not negotiate it (§4). That is a
  misbehaving or confused peer, and the operator should see it.

### 4. Names and versions of individual extensions

- **Capability names** are short lowercase identifiers (`identity`, `vpn`, `mappings`, `quic`,
  `masque`). An extension that changes incompatibly gets a new integer version under the same
  name (`vpn` 1 → 2), never a new name.
- **The offer** lists, for each name, every version the client implements. **The answer** picks
  at most one version per name (normally the highest common one), or leaves the name out. Unknown
  names are ignored both ways, so a newer peer can talk to an older one.
- **Server policy** may accept fewer than both sides implement. For example, `vpn` is accepted
  only if the server was started with its VPN flags, and per user only if the authfile allows it
  (the per-user ACL is designed by each extension).
- **Wire names** for an extension's own SSH global requests and channel types follow the SSH
  local-name convention (RFC 4250 §4.6.1): `<name>@<domain>`, for example `tun@<domain>` or
  `mapping-add@<domain>`.
  - Plain names are reserved to IANA and to Go chisel's own `config`/`ping`/`chisel`.
  - Where OpenSSH already defines a type (`tun@openssh.com`, for crs-10g.2), the extension may
    reuse it unchanged.
- **The domain is a runtime parameter, never built in** (open question 2, decided by the
  maintainer). The project does not hardcode one: each deployment names a domain it controls.
  - **Name.** `--extension-domain <domain>` on both commands, valid only with `--extended`
    (like every extension flag, §1), and `extension_domain: String` in both embedding `Config`s
    (empty: unset). Tests use `jlcodesource.github.io`.
  - **The server's domain is the session's domain.** The server puts its domain in the answer
    (`{"ChiselRsExtensions":{"V":1,"Accept":{…},"Domain":"example.org"}}`) and both peers use it
    for every wire name in that session. So only the server has to be configured, and a fleet of
    clients follows it. The alternative, each side configured and compared, needs every client
    reconfigured when a server changes its domain, and turns a typo into a failed negotiation.
    The answer is inside SSH, after the host-key check (§2), so it is as trustworthy as the
    server itself.
  - **A client may pin a domain.** A client that sets `--extension-domain` uses it as an
    expectation: if the answer names another domain, or none, the client logs it and drops every
    agreed extension that needs wire names, keeping the others. A client that does not set one
    takes the server's.
  - **Unset means no wire names.** A server without a domain accepts no extension that needs wire
    names, and sends no `Domain`; such extensions are simply not agreed. There is no fallback to a
    built-in domain. Extensions without wire names of their own (for example one that only adds
    an auth method, or reuses `tun@openssh.com`) need no domain.
  - **Validation.** A hostname-like string: dot-separated labels of ASCII letters, digits and
    `-`, each 1 to 63 bytes, not starting or ending with `-`, at most 253 bytes in all; no `@`.
    An invalid value is a config error at `Client::new` / `Server::new` (and so in the binary).
    A client that receives an invalid `Domain` in an answer treats the answer as malformed.
  - Each extension's capability says whether it needs wire names, so negotiation knows which
    ones a missing or mismatched domain turns off.
- **Extensions only add things.** An extension can add config keys inside its offer object, new
  global requests, new channel types and new auth methods. It never changes the meaning of an
  existing chisel message (`config`, `ping`, the `chisel` channel and its payload). That is what
  keeps the negotiated and non-negotiated paths in the same code and the same tests.
- **The receiving peer enforces it.** It treats an extension's requests and channels as unknown
  unless that extension was agreed for the session, exactly as it treats them today: it rejects
  the channel, and (on the chisel-rs side) replies failure to the request. A peer cannot unlock an
  extension by skipping negotiation.

### 5. The guarantee: no flag, no change

Without `--extended`, nothing chisel-rs sends changes: no extra header, subprotocol, `config`
key, reply payload, auth method or log line. Enforced by:

1. **The four-combo ratchet, unchanged.** No line of `conformance/expectations/<combo>.txt`
   changes because of extension work. Extension PRs touch only the extension suite (§6).
2. **Golden bytes.** Unit tests already pin the `config` encoding to Go's
   (`crates/client/src/config.rs`). New tests pin that the encoder with `extended = false` emits
   exactly Go's bytes, and that the server's success reply has no payload when there was no offer.
3. **An extended-but-alone lane.** `EXTENDED=1 make ratchet` re-runs the **whole parity suite**
   with every Rust binary started with `--extended` (the matrix wraps the Rust binary in a shim
   that adds the flag after the subcommand), against the **same** expectations files.
   - In go-rust and rust-go this proves the stronger promise: extension mode facing a Go peer
     behaves exactly like plain chisel.
   - In rust-rust both sides negotiate an empty set of features in use, which proves that
     negotiating alone changes no observable behaviour.
   - This lane runs in CI next to the plain matrix once the flag exists. A parity test that fails
     only here is a bug in extension mode.

### 6. Test organisation

- **Parity suite** (`conformance/*_test.go`, four combos, `expectations/<combo>.txt`): unchanged,
  never passes `--extended`. Also run in the extended-but-alone lane (§5).
- **Extension suite**: a Go package `conformance/ext/` in the same module, black-box like the
  parity suite and using the same harness. Run by `EXT=1 make ratchet`, gated by
  `conformance/expectations/ext/<combo>.txt`, kept sorted and only ever growing, like every
  expectations file.
  - These tests must know which side is Rust, because they pass `--extended` only to Rust
    binaries (Go rejects the unknown flag). For this lane only, the matrix exports
    `CHISEL_CLIENT_IMPL` and `CHISEL_SERVER_IMPL` (`go`/`rust`), read through a harness helper.
    The parity suite stays implementation-blind.
  - **rust-rust**: the extensions themselves (`TestExt<Name>…`), plus negotiation itself
    (versions, unknown names, policy refusal, malformed answer, traffic for an extension that was
    not agreed being refused).
  - **go-rust / rust-go**: `TestExtFallback…`. The Rust side has `--extended` (and the feature's
    flags), the Go side is plain. They check the compatible-mode log line, that plain tunnels
    work, that a feature needing the extension fails clearly, and that no extension traffic
    reached the Go peer.
  - **go-go**: no extension tests apply; its file stays empty. A test that skips because its
    combo does not apply is not listed, as with the slow lane.
  - Implemented: `make ratchet-ext`; the package doc (`conformance/ext/doc.go`) and
    `conformance/README.md` say how to add a test, with `harness.RequireCombo`,
    `harness.Extended` and `ext.Domain` as its helpers. The extended-but-alone lane (§5) is
    `make ratchet-extended`, through the `cmd/extshim` wrapper. CI runs both
    (`conformance.yml`: `extended-combo`, `ext`).
- **Rust unit tests** cover the offer and answer encoding, version selection and policy, in the
  crate that owns negotiation (`chisel-rs-core` for the JSON types, client and server for the
  behaviour).
- behaviour.md gets an "Extensions" section with its own row numbers. Extension rows cite
  chisel-rs code and the extension tests, not Go.

### 7. Embedding API (decision 0004)

- `server::Config` and `client::Config` get `pub extended: bool` (default `false`). The structs
  are `#[non_exhaustive]` with `Default`, so this is not a breaking change (0004 §2). Each
  extension adds its own fields (for example `client::Config.key`). Setting one with
  `extended = false` is a config error at `Client::new` / `Server::new`, mirroring the CLI rule
  in §1.
- The client exposes what was agreed for the current connection:
  `Client::extensions() -> Option<Extensions>`. `None` means not connected; `Some` with an empty
  set means compatible mode. A connection event may add this later, if 0004's API gets events.
  The server exposes it per session wherever sessions become visible to embedders.
- Negotiation lives in the library, not the CLI, so an embedded client and an embedded server
  negotiate exactly as the binaries do.

## Consequences

- Every v0.3 extension starts from one rule set: one flag, one negotiation point, one naming and
  versioning scheme, and one test layout. Their designs (crs-10g.2.1, crs-10g.6.1, crs-10g.7,
  crs-10g.10, crs-10g.13) only need to define their own capability, wire names and policy.
- Plain mode stays provably Go chisel: the unchanged ratchet, golden bytes, and the
  extended-but-alone lane.
- A chisel-rs client gains nothing from `--extended` against a Go server except a clear log
  line, which is the intent.
- Costs:
  - one more matrix lane (`EXTENDED=1`) and one more expectations family (`ext/`) in CI;
  - an implementation detail of the ext lane (`CHISEL_*_IMPL`) that the parity suite must never
    read;
  - extension features cannot be negotiated before authentication except through SSH's own
    auth-method negotiation, which is enough for the planned identity extension.

## Open questions for review

1. Flag name: confirm `--extended` (recommended) over `--non-compatible`.
2. The domain for `<name>@<domain>` wire names (§4). Decided: a runtime parameter,
   `--extension-domain`, carried in the server's answer; never a built-in domain.
3. Should a missing required extension stop the client by default (as `--key` without a
   password fallback naturally does), or only fail the affected remotes? This design leaves it to
   each extension. A global `--extended=required` could be added later if operators want it.
4. Whether the chisel-rs server should keep replying failure to unknown global requests, or
   match Go's silence. It is invisible to Go peers either way. Failure is friendlier to future
   chisel-rs peers, silence is closer to Go. This design assumes the current behaviour stays.

## Implementation order (after acceptance)

1. The `--extended` flag and `Config.extended`, the help block, the "needs `--extended`" checks,
   and golden-byte tests for the off path (red/green/refactor, nothing negotiated yet).
2. Offer and answer types, version selection, the client/server log lines, `Client::extensions()`.
3. The matrix `EXTENDED=1` shim lane and the `conformance/ext/` package with the
   `CHISEL_*_IMPL` export. First tests: negotiation and Go fallback.
4. Then the extensions, each in its own bead: identity first (crs-10g.6), which VPN and
   QUIC depend on.
