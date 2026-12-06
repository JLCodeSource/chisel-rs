# 0012: One-command chains (`--chain`), like `ssh -J`

Status: accepted and implemented (bead crs-383, phase 2 of crs-10g.9, epic crs-10g). The maintainer answered the
open questions on 2026-12-05; the answers are folded into the text below and listed under
"Decisions on the open questions".

Builds on [0004](0004-embedding-api.md) (embedding API), [0005](0005-extension-mode.md)
(`--extended`, the ext test lane) and [0006](0006-client-key-identity.md) (client keys). The
patterns it replaces are in [chaining.md](../chaining.md). Go source references are relative to
`upstream/chisel/`; protocol sections (§) refer to [protocol.md](../protocol.md).

## Context

Today a chain of chisel servers is one client process per hop, started in order, each reaching its
server through a local or SOCKS remote of the client before it ([chaining.md](../chaining.md),
patterns 1 to 6, tested in all four combos by `conformance/chain_test.go`). That works with Go
chisel, but it costs one process, one local port and one set of flags per hop, and the processes do
not know about each other. crs-383 asks for the whole chain from one invocation, the way OpenSSH's
`ProxyJump` (`ssh -J`) builds it.

What Go does with the manual chain today, which this design keeps on the wire and improves locally:

- **A forward remote is a `chisel` channel whose extra data is the destination.** The client's
  proxy opens `OpenChannel("chisel", []byte(remote))` for every accepted connection
  (`share/tunnel/tunnel_in_proxy.go:174`). The server checks the destination against the user's
  ACL (`share/tunnel/tunnel_out_ssh.go:55-63`, re-resolved from the live user index per channel,
  `server/server_handler.go:166-175`), dials it **before** accepting, and rejects the channel with
  the dial error if that fails (`tunnel_out_ssh.go:64-77`). The accepted channel is a plain byte
  stream (`handleTCP`).
- **The client's transport is any byte stream.** Go dials with `websocket.Dialer`, whose
  `NetDialContext` is the library's `Config.DialContext` (`client/client.go:45`,
  `client/client_connect.go:89-96`), then runs `ssh.NewClientConn` over the WebSocket
  (`client_connect.go:107-110`). Nothing in the handshake depends on the stream being a TCP socket.
  The chisel-rs client is the same: `ws_upgrade` / `ws_upgrade_tls` and russh's `connect_stream`
  are generic over `AsyncRead + AsyncWrite` (`crates/tunnel/src/ws.rs:155-188`,
  `crates/client/src/connect.rs:652-701`); only `dial_server` returns a `TcpStream`
  (`connect.rs:566-570`).
- **Each process reconnects on its own.** Every client runs `connectionLoop` with its own backoff,
  1 s doubling to 5 min by default (`client/client_connect.go:20-75`, defaults at
  `client/client.go:107-118`). Local listeners outlive the SSH session (`client.go:269-276`), and a
  connection accepted while the tunnel is down waits up to `SSH_WAIT` (35 s) for it, then is
  dropped (`share/tunnel/tunnel.go:110-135`, `tunnel_in_proxy.go:168-172`). So when hop 1 drops,
  hop 2's client still connects to hop 1's local port, waits up to 35 s, fails, and backs off. Its
  backoff keeps doubling while hop 1 is down, so after hop 1 is back, hop 2 can sit out up to its
  current backoff (up to 5 min) before it tries again. Hop 3 waits behind hop 2 the same way.
  chisel-rs mirrors all of this (`crates/client/src/connect.rs:304-377`, `:455-462`).
- **A server accepts a `config` with no remotes**, and checks each remote it gets against the user's
  ACL by `UserAddr()` at `config` time (`server/server_handler.go:124-146`,
  `share/settings/remote.go:243-251`). It logs the remotes in its `Open` line
  (`server_handler.go:156-157`).

## Decision

### 1. CLI

```sh
chisel client --extended --chain https://a.example:8080,https://b.internal:9090 \
  https://c.internal:7070 127.0.0.1:5432:target.internal:5432

chisel client --extended --chain @hops.json https://c.internal:7070 \
  127.0.0.1:5432:target.internal:5432
```

- **`--chain <hops>`** lists the **jump hops**, in order from this machine outwards. The positional
  server stays the **last hop**, and every existing flag (`--auth`, `--fingerprint`, `--header`,
  `--hostname`, `--sni`, `--tls-*`, `--keepalive`) keeps applying to it. A chain's last hop is
  therefore configured exactly like a single client today, and dropping `--chain` gives back a
  plain client to the same server.
- **The list form**, `--chain url1,url2`: server URLs as the positional server takes them (scheme
  optional, default ports as in `client/client.go:75-92`). List hops inherit the last hop's
  **TLS verification options** (`--tls-ca`, `--tls-skip-verify`), which are usually the same across
  one organisation's servers. They get **no** auth, fingerprint, headers, SNI or client certificate,
  and inherit none of those: a fingerprint or password meant for the last server would be wrong for
  the others, and silently sending a password to every hop is worse than refusing. For anything
  beyond that, use a file.
- **The file form**, `--chain @path`: a JSON file, strict like 0006's identities file (unknown
  fields fail the load, with the field and hop index in the message):

  ```json
  {
    "hops": [
      {
        "server": "https://a.example:8080",
        "auth": "alice:…",
        "fingerprint": "…",
        "headers": ["X-Team: ops"],
        "hostname": "a.example",
        "tls": {"ca": "/etc/chisel/a-ca.pem"},
        "proxy": "http://proxy.corp:3128",
        "keepalive": "25s"
      },
      {
        "server": "https://b.internal:9090",
        "key": "~/.config/chisel/id_ed25519",
        "fingerprint": "…",
        "tls": {"sni": "b.example", "skip_verify": false, "cert": "…", "key": "…"}
      }
    ]
  }
  ```

  - Per hop: `server` (required), `auth` or `auth_env` (the name of an environment variable
    holding `user:pass`, as `$AUTH` does for `--auth`; at most one of the two), `key` (0006, needs
    that hop's server to accept client keys), `fingerprint`, `headers`, `hostname`, `tls.{skip_verify,ca,cert,key,sni}`, `proxy`,
    `keepalive`. These are exactly the per-connection flags of `chisel client`, with the same
    validation and error text (`client.go:119-194`).
  - The file holds jump hops only, like the list.
  - JSON, not the TOML sketched earlier in chaining.md: every chisel file so far is JSON (the
    authfile, 0006's identities file), and the workspace already depends on `serde_json`
    (`Cargo.toml:32`). The maintainer chose JSON (open question 1).
  - The file can hold passwords (or use `auth_env` to keep them out of it). The client warns, once, when it is readable by group or others
    (Unix), as OpenSSH does for keys. It does not refuse to run: Go's `--authfile` has no such
    check either.
- **`--proxy`** keeps its meaning: how *this machine* reaches the first server. With `--chain` that
  is hop 1. A file hop's `proxy` is a proxy reached **through the previous hop** (for hop 1, through
  nothing; setting both `--proxy` and hop 1's `proxy` is an error). The proxy handshakes in
  `crates/client/src/proxy.rs:124-157` are already generic over the stream, so a proxy behind a hop
  costs nothing extra.
- **Chain-wide flags**: `--max-retry-count`, `--min-retry-interval`, `--max-retry-interval`, `-v`,
  `--pid`. They apply to every hop (§5).
- **Validation at start-up**, before anything is bound or dialled: every hop's URL, auth, TLS files
  and fingerprint are checked as `NewClient` checks them, and the error names the hop
  (`chain hop 2 (b.internal:9090): Failed to load file: …`). At most 16 jump hops; a longer chain
  is almost certainly a mistake, and each hop nests one more SSH session.

### 2. How hop n+1 runs inside hop n

```
local app -> [remote listener] -> SSH 3 (to C) -> chisel chan "c.internal:7070" -> SSH 2 (to B)
          -> chisel chan "b.internal:9090" -> SSH 1 (to A) -> TCP/TLS/WebSocket -> A
```

1. Hop 1 connects exactly as a client does today: TCP (through `--proxy` if given), TLS for
   `https`, the WebSocket upgrade with `chisel-v3`, SSH, password (or key) auth, then `config`.
2. For hop k+1, the client opens an ordinary **`chisel` channel** on hop k's SSH session with extra
   data `host:port` of hop k+1's server, the same request a forward remote makes
   (`tunnel_in_proxy.go:174`; chisel-rs `open_channel`, `connect.rs:884-894`). Server k checks its
   ACL, dials hop k+1's server and accepts.
3. The accepted channel becomes hop k+1's transport (russh `Channel::into_stream`,
   `vendor/russh/src/channels/mod.rs:663`). On it the client runs the optional proxy handshake, then
   TLS if hop k+1 is `https` (SNI from hop k+1's URL, `hostname` or `sni`), the WebSocket upgrade
   with hop k+1's `Host`, path and headers, and SSH with hop k+1's credentials and fingerprint
   check. All from the generic functions listed in Context.
4. The last hop sends `config` with the user's remotes, and its session is the one the local
   listeners and reverse remotes use, exactly like a single client's.

Every server in the chain sees a normal chisel client: a WebSocket upgrade, an SSH session, a
`config`. The earlier servers also see a normal `chisel` channel to the next server's address,
which their authfile must allow, as in chaining.md pattern 1. Each hop's encryption and host-key
check is end to end between this client and that server, as with the manual chain: server A only
ever carries hop 2's ciphertext.

**What the jump hops declare in `config`.** A jump hop sends one remote, `stdio:<next host:port>`,
the existing syntax for "one connection to that destination, nothing listening"
(`share/settings/remote.go:31-32, 68-69`). It is never served as a stdio remote: the client only
uses that session to open the channel for the next hop. Three reasons:
- the server checks it against the user's ACL at `config` time (`server_handler.go:128-133`), so a
  denied next hop fails at once with Go's own `access to 'b.internal:9090' denied`, naming the hop,
  instead of a bare `access denied` on the channel later;
- it is what the server's `Open (user=… remotes=…)` line shows (`server_handler.go:156-157`), so
  the operator of a jump server can see the session is a jump to b.internal:9090;
- it is something a Go client could send: no new key, no new meaning.

The channel's own ACL check still applies on every open (`tunnel_out_ssh.go:55-63`). The maintainer
chose `stdio:<next>` (open question 2).

### 3. Gated by `--extended`, without negotiation

The maintainer's decision (crs-383 notes, 2026-12-05): **`--chain` is valid only together with
`--extended`**. Go chisel has no such command, so it belongs with the extensions in the help text and
in the docs, under 0005 §1's rule that an extension feature is two explicit decisions.

- `--chain` without `--extended` is a parse error that names it, as 0005 §1 requires:
  `--chain needs --extended (chisel-rs extension; Go chisel has no one-command chains)`. Same for
  `client::Config.chain` without `extended = true` at `Client::new` (§4).
- The flag appears in the `chisel-rs extensions:` help block (0005 §1), after Go's text.
- **The gate may be dropped later** (open question 5): chains send nothing new on the wire, so
  making `--chain` work without `--extended` would break nobody.
- **The gate is local only.** There is no capability for chains and nothing to negotiate: every hop
  is an ordinary client and every hop-to-hop link an ordinary `chisel` channel (§2). A jump server
  needs no `--extended`, no new version and no new configuration beyond its ACL.
- Because the client is `--extended`, it sends 0005's `ChiselRsExtensions` offer in each hop's
  `config`, as any extended client does. A Go server ignores the key (0005 §2's table), an
  extended chisel-rs server answers per hop. Each hop's own extensions (for example a hop's `key`,
  0006) are therefore negotiated hop by hop, independently. The chain itself never depends on any of
  them.

### 4. Embedding API (decision 0004)

Additive, under 0004 §2 and §6 (`#[non_exhaustive]` structs with `Default`):

```rust
// crates/client/src/handle.rs, re-exported by chisel_rs::client
#[derive(Debug, Clone)]       // Default: keepalive 25 s, as Config
#[non_exhaustive]
pub struct Hop {
    pub server: String,
    pub fingerprint: String,
    pub auth: String,
    pub keepalive: Duration,
    pub headers: Vec<(String, String)>,
    pub tls: TlsConfig,          // the existing struct; server_name is the hop's SNI / Host
    // Added later, additively: `proxy` (reached through the previous hop) with the chain
    // file, and `key` (0006) with the identity extension.
}

pub struct Config {
    // … existing fields …
    /// Jump hops, from this machine outwards; `server` is the last hop. Empty: no chain.
    /// Needs `extended`.
    pub chain: Vec<Hop>,
}
```

- `Client::new` validates every hop like the top-level fields, and returns the new
  `Error::Chain { hop: usize, source: Box<Error> }` (1-based hop, with the hop's own `Error` such as
  `Tls` or `Auth` inside), so the existing variants keep their meaning. Its text is
  `chain hop 2: invalid auth string, expected <user>:<pass>`. A non-empty `chain` with
  `extended = false` is dev's `Error::Extension("chain requires extended")`, from the same
  `require_extended` check as every other extension setting (decision 0005 §7).
- `Config.proxy` (`--proxy`) reaches the first server this machine connects to: hop 1 when there
  is a chain, the last hop otherwise.
- `Client::ready()` keeps its meaning: the **last** hop is connected, so the remotes work.
- For the GUI (crs-10g.8, 0010), a later, additive `Client::hops() -> Vec<HopState>` can report each
  hop's state (`Connecting`, `Connected { latency }`, `Waiting { for_hop }`, `Failed(reason)`). Not in
  v1: it comes with crs-10g.8 (open question 6).
- The CLI builds `Config.chain` from `--chain`; there is no chain code in the CLI crate beyond
  parsing (0004 §7: the CLI on the API).

### 5. Lifecycle, reconnects and errors

**One supervisor per hop, each waiting for the one before it.** Each hop k runs the existing
session loop (`connect.rs:343-431`), with two changes:
- its dial is "open a `chisel` channel on hop k−1's live session" instead of a TCP connect;
- before each attempt it **waits for hop k−1 to be up** (the `Live` watch, `connect.rs:452-462`),
  without a timeout. Waiting for an earlier hop is not an attempt: it does not grow hop k's backoff
  or count against `--max-retry-count`.

What follows:
- **Start-up** brings the hops up in order, each as soon as the previous one is connected.
- **A middle hop drops.** When hop k's SSH session ends, the channels it carries close, so hops
  k+1..n see their transport end and their sessions end too (logged as `Disconnected` per hop).
  As a backstop, hop k+1 also disconnects as soon as the session it runs through is no longer
  hop k's live one, and a session or attempt that ended that way does not count as an attempt
  (no `Connection error` line, no backoff); a backoff wait ends early when hop k changes.
  Hops 1..k−1 stay up. Hop k reconnects with its own backoff; the hops behind it wait for it, then
  reconnect at once. This fixes the manual chain's worst case (Context): a later hop never sits out
  a backoff that grew while an earlier hop was down.
- **A dead hop is noticed by its own keepalive.** Each hop pings its own server (`keepalive`, per
  hop), and a failed ping closes that hop's session (`connect.rs:533-553`). Hops behind it then
  follow as above.
- **Local listeners** of the user's remotes are bound once, before connecting, and outlive every
  reconnect, as today (`connect.rs:312-321`). A connection that arrives while any hop is down waits
  up to `SSH_WAIT` for the last hop, as Go's does.
- **Giving up**: each hop counts its own failed attempts. When any hop exhausts
  `--max-retry-count`, the client logs `Give up` for that hop and stops with the existing
  `connection attempts exhausted` error, naming the hop.
- **A session counts as stable** (and resets its hop's backoff) after 5 s, per hop, as today
  (`connect.rs:290-291`; Go `client_connect.go:142`).

**Logging.** Each jump hop logs with a forked prefix, in Go's `Fork` style (`session#N`,
`conn#N`): `client: hop#1(a.example:8080): Connected (Latency 12ms)`. The **last hop logs without a
prefix**, exactly the lines a single client logs (`Connecting to …`, `Connected (Latency …)`,
`Disconnected`), so scripts and the parity log tests that watch a client's lines still work. Lines
specific to the chain:

```text
client: Chain: a.example:8080 -> b.internal:9090 -> c.internal:7070
client: hop#2(b.internal:9090): Connecting to wss://b.internal:9090 via hop#1
client: hop#2(b.internal:9090): Waiting for hop#1
client: hop#2(b.internal:9090): Connection error: through hop#1: access denied
client: Connecting to wss://c.internal:7070 via hop#2
```

**Errors name the hop that failed and the cause, in Go's words:**
- refused channel to the next hop: the server's rejection text (`access denied`, or the dial
  error, `tunnel_out_ssh.go:55-77`), as `through hop#k: …` on the hop that asked for it;
- `config` refused: Go's `access to '…' denied` (§2), on the jump hop;
- authentication or fingerprint failure: the existing lines (`Authentication failed`,
  `Invalid fingerprint (…)`, `client.go:216-235`), under the hop's prefix;
- WebSocket upgrade or TLS failure: the existing text, under the hop's prefix.

### 6. What stays out of v1

- **Remotes on jump hops** (for example a SOCKS remote on hop 1 as well): one client, one set of
  remotes, at the last hop. Run a second client for the rest.
- **Branching chains** (two last hops sharing hop 1): not expressible; run two clients.
- **A chain-aware server** of any kind: there is none, by design (§3).
- **Reverse SOCKS through two servers** (chaining.md pattern 6) stays a two-client pattern: its
  clients connect to *different* servers for different purposes, which is not a chain of jumps.

## Test plan

The parity suite is untouched: `conformance/chain_test.go` keeps testing the manual chain in all
four combos, and is the reference for what a one-command chain must match. The new tests live in the
ext lane that crs-10g.1 adds (`conformance/ext/`, `EXT=1 make ratchet`,
`conformance/expectations/ext/<combo>.txt`, 0005 §6).

**Combos.** `--chain` is a Rust client feature, so the tests run where the client is Rust:
- **rust-go**: a chisel-rs `--extended --chain` client and **Go servers on every hop**. This is
  the wire-compatibility proof: nothing about a chain needs a chisel-rs server.
- **rust-rust**: the same tests against chisel-rs servers.
- go-go and go-rust have no `--chain` client, so these tests skip there and are not listed, as 0005
  §6 says for combos that do not apply.

**Conformance tests**, reusing `chain_test.go`'s topologies (same servers, same targets, one command
instead of one client per hop):

| New test (`conformance/ext/chain_test.go`) | Mirrors | Checks |
|---|---|---|
| `TestExtChainTwoHops` | `TestChainThroughALocalRemote`, `TestChainThroughASocksRemote` | round trip through A then B; A's log shows `remotes=stdio:127.0.0.1:<B>` |
| `TestExtChainThreeHopsTCP` | `TestChainThreeHopsTCP` | round trip through A, B, C; no SOCKS on any server |
| `TestExtChainUDPThroughTwoHops`, `…ThreeHops` | the two UDP chain tests | datagrams leave as UDP at the last server |
| `TestExtChainBehindAnHTTPProxy` | `TestChainBehindAnHTTPProxyThenASocksHop` | `--proxy http://…` reaches hop 1; proxy count > 0 |
| `TestExtChainReverseRemoteAtLastHop` | `TestChainReverseSocksThroughTwoServers` (the reverse half) | `R:…:socks` on the last server (`--reverse`), reached through hop 1 |
| `TestExtChainFilePerHopAuthAndFingerprint` | `auth_test.go`, `fingerprint_test.go` | each server with its own `--authfile`/key; per-hop `auth` and `fingerprint` from `@file` |
| `TestExtChainWrongFingerprintNamesTheHop` | | hop 1 pinned wrongly: the error names hop#1, nothing reaches hop 2 |
| `TestExtChainDeniedNextHopNamesTheHop` | | A's authfile does not allow B: `access to '…' denied` under hop#1 |
| `TestExtChainMiddleHopRestart` | `disconnect_test.go` | `Server.Restart` (`conformance/harness/chisel.go:56`) on B: C's session drops and comes back without waiting out a backoff; A's session stays up |
| `TestExtChainNeedsExtended` | | `--chain` without `--extended` fails with the message naming `--extended` |

**Rust tests:**
- unit: the list and file grammars (each field, unknown field, hop index in errors, `--proxy` with a
  hop-1 `proxy`, the hop limit, the permissions warning); `Config.chain` validation and
  `Error::Chain`;
- in process (embedded servers and client, `crates/client` or `chisel-rs` tests): two and three hops;
  a middle hop's server stopped and restarted, checking that the later hop's backoff did not grow
  while waiting; `Client::ready` only once the last hop is up; teardown (`Client::close` drops every
  hop's session and the listeners).

## Consequences

- One process, one command and no local ports for a chain, with each hop still authenticated and
  pinned on its own, and still a plain Go-compatible client on the wire.
- Reconnects are coordinated: a later hop waits for the earlier one instead of backing off against
  it.
- The client's connect path becomes generic over its transport (a refactor with no behaviour
  change), which other extensions that tunnel a session (QUIC, 0008) can reuse.
- Costs: one more file format (small, strict), per-hop logging, and an ext lane whose rust-go combo
  needs several Go servers per test (the harness already starts them).

## Decisions on the open questions

Answered by the maintainer on 2026-12-05 (bead crs-383 notes):

1. **Chain file format**: JSON, as recommended.
2. **What a jump hop declares in `config`**: `stdio:<next>`, as recommended (§2).
3. **List-form hops**: they inherit the last hop's TLS verification options (`--tls-ca`,
   `--tls-skip-verify`), and nothing else (§1).
4. **Credentials**: the file accepts `auth_env`, the name of an environment variable holding a
   hop's `user:pass` (§1).
5. **The gate**: `--extended` stays for now, and the door stays open: since chains send nothing
   new on the wire, the gate may be dropped later without breaking anyone.
6. **`Client::hops()`**: later, with crs-10g.8, not in the first version of chains.

## Implementation order

1. **Generic transport** in `crates/client/src/connect.rs`: `connect_session` takes a dialler that
   yields any `AsyncRead + AsyncWrite` stream (today: TCP through the proxy). A refactor with no
   behaviour change; the parity ratchet proves it. Done (PR #213).
2. **`Hop`, `Config.chain`, `Error::Chain`** and the per-hop supervisor (§5): in-process tests with
   embedded servers. Needs crs-10g.1's `Config.extended`.
3. **CLI**: `--chain` list and `@file`, the "needs `--extended`" check, the help block, the
   permissions warning. Done (PR #225); the file has no per-hop `proxy` yet (`Hop` has none).
4. **Ext conformance tests** (table above) in rust-go and rust-rust, `behaviour.md` extension rows,
   and chaining.md's one-command section turned from a pointer into a how-to. Done
   (`conformance/ext/chain_test.go`, behaviour.md B-187 and B-188); `TestExtChainNeedsExtended`
   runs in both combos, since it needs only the chisel-rs client.
5. Later, with crs-10g.8: `Client::hops()`, and per-hop `key` once 0006's
   identity extension lands.
