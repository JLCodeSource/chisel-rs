# 0001: SSH library for the Rust port

Status: accepted (spike crs-7lg.2). Evidence: `spikes/rust-client` (integration
test `tests/go_server.rs`, green against a stock Go server built from the repo root).

> The spikes were retired in crs-k5l (see git history before that commit). Their Go-server
> tests live on in `crates/cli/tests/go_server.rs` and the conformance suite; the Go original is
> now at `upstream/chisel` and the russh fork at `vendor/russh`.

## Verdict

**KEEP russh, but not unmodified.** Stock russh 0.54.5 cannot speak chisel's
dialect. Three gaps were found; all were closed with a small patch (~100 lines,
vendored at `spikes/rust-client/vendor/russh`). The production port must either
carry a fork or upstream these changes. Replacing russh would mean writing a
transport/kex/cipher stack, which is far more work than the patch.

## Reconciliation (crs-e5z): one russh, one patch set

The two spikes had vendored different russh versions (0.54.5 and 0.65.4) with different
patches. They are replaced by a single patch-tracked copy of the latest release,
**russh 0.65.4, at `vendor/russh`**. Every chisel change is listed, with its
driving test, in `vendor/russh/CHISEL_PATCHES.md` (so each can be upstreamed
separately) and marked `CHISEL PATCH` in the source. Both spikes (and the production
crates, bead crs-b9u.1) point at it with a path dependency / `[patch.crates-io]`.

| # | Gap | Patch | Driven by (stock Go binary) |
|---|-----|-------|-----------------------------|
| 1 | `SSH-chisel-v3-` banner | accepted in `ssh_read.rs` | unit test + every Go-driven test |
| 2 | server: unknown channel type keeps extra data | `Handler::channel_open_unknown` | Go client -> russh server echo |
| 3 | server: unknown global request, reply payload | `Handler::global_request_unknown` -> `GlobalRequestReply` | Go client: `config` error text, `ping`/`pong` |
| 4 | server-initiated custom channels (reverse) | `server::Handle::channel_open_custom` | Go client `R:` remote via russh server |
| 5 | client: global request with reply payload (incl. failure text) | `client::Handle::global_request` | russh client -> Go server `config` error |
| 6 | client: custom channel open with extra data | `client::Handle::channel_open_custom` | russh client -> Go server echo |
| 7 | client: server-opened unknown channel with extra data | `client::Handler::server_channel_open_custom` | Go server `--reverse` -> russh client |

Resolved gaps from the sections below: server gap 3 (config/ping) is now patched
(patch 3), and "server-initiated `chisel` channels" is now patched (patches 4 and 7).
Still open (filed as beads): the client side has no hook for global requests sent by the
server (the Go server pings clients too); and every item under "Not covered" that is not
named above.

Note for contributors: 15 of russh's own tests (ssh-agent, `russh_matches_openssh`,
certificate auth) need the `ssh`/`ssh-agent` binaries and fail without them; they fail
identically on the pristine crate.

## What worked unmodified
- SSH transport over a websocket byte-stream (`client::connect_stream`).
- Kex, cipher and the Go server's ECDSA P-256 host key negotiated with russh
  defaults (no config needed). The test does not log the negotiated algorithms.
- Password auth (`authenticate_password`) against `--auth user:pass`.
- Channel data in both directions, and EOF/close, through `Channel::into_stream`.

## Gaps and workarounds
1. **Banner.** Go server sends `SSH-chisel-v3-server`
   (`server/server.go`, `ServerVersion: "SSH-" + ProtocolVersion + "-server"`);
   russh only accepts `SSH-2.0-`/`SSH-1.99-` (`src/ssh_read.rs`). Without a patch
   the handshake ends in `Disconnected`. Patch: also accept `SSH-chisel-v3-`.
   The client banner we send is unchecked by Go (`ssh.NewServerConn` only needs `SSH-`).
2. **Custom global request.** Chisel's `config` handshake
   (`client/client_connect.go:126`, `server/server_handler.go`) is a global
   request with a raw JSON payload and a reply (success/failure + payload).
   russh has no public API for arbitrary global requests. Patch:
   `Handle::global_request(name, payload)`, with a new `GlobalRequestResponse::Custom`.
3. **Custom channel type with extra data.** Chisel opens channel type `chisel`
   whose extra data is the raw remote string (`share/tunnel/tunnel_in_proxy.go`).
   russh only offers session/x11/direct-tcpip/streamlocal opens. Patch:
   `Handle::channel_open_custom(kind, extra)`.

Not a russh gap but a websocket one:
4. **Subprotocol echo.** Go's gorilla `Upgrader` has no `Subprotocols`, so the
   server accepts `Sec-WebSocket-Protocol: chisel-v3` but never echoes it back.
   `tokio_tungstenite::connect_async` rejects that ("Server sent no subprotocol").
   Workaround: hand-written HTTP upgrade (verify `Sec-WebSocket-Accept`), then
   `WebSocketStream::from_raw_socket`. The server also routes on the *request*
   header, so the header must be sent.
5. **Flush.** The `AsyncWrite` adapter over the websocket sink must flush on
   write; russh does not always flush, and the handshake hangs otherwise.

## Not covered by the spike (follow-ups for the real client/server)
- Server-initiated `chisel` channels (reverse tunnels): russh has
  `should_accept_unknown_server_channel`, but the extra data is not exposed in
  `server_channel_open_unknown`; needs another patch.
- Server side: custom `config` global request handling, and password-auth
  callbacks with per-user state, were not tried.
- `ping` global request (server replies `pong`), host-key fingerprint check,
  wss://, proxies, and large-transfer/window behaviour.
- Go's websocket read limit (`WS_READ_LIMIT`, 512 KiB default) versus russh packet sizes.

## Server-side findings (spike crs-7lg.3)

Evidence: `spikes/rust-server` (`tests/go_client.rs`: stock Go **client** →
russh **server** → echo; plus correct/wrong password). Green with a vendored,
patched russh **0.65.4** (note: the client spike used 0.54.5; versions must be
reconciled, see the bead filed below). Verdict unchanged: **keep russh with patches**.

Worked unmodified: SSH over a websocket adapter via `server::run_stream`, kex/cipher
with the Go client defaults, an ephemeral Ed25519 host key (Go client does not pin
without `--fingerprint`), `Handler::auth_password`, and `Channel::into_stream` +
`copy_bidirectional` to a dialed TCP destination.

Gaps (server side):
1. **Banner.** Same as client side: russh rejects the Go client's
   `SSH-chisel-v3-client` id (`src/ssh_read.rs`, "invalid SSH version string").
   Patch: accept `SSH-chisel-v3-`.
2. **`chisel` channel type is rejected before reaching the handler.** russh 0.65.4
   answers unknown types with `SSH_OPEN_UNKNOWN_CHANNEL_TYPE` (`server/encrypted.rs`)
   and discards the raw extra data (the destination, `share/tunnel/tunnel_out_ssh.go:41`).
   Patch: `ChannelType::Unknown` keeps `data`, new `Handler::channel_open_unknown(channel, typ, data, reply, session)`
   (~25 lines). The 0.65 `ChannelOpenHandle` (`accept()`/`reject(reason)`) fits chisel's
   dial-then-accept flow, including rejecting with `ConnectFailed`.
3. **`config` global request cannot be handled (not patched).** russh answers any
   unknown global request with a bare `REQUEST_FAILURE` and no handler hook. The Go
   client tolerates this: it only inspects the reply *payload* (`client/client_connect.go:127-139`
   ignores the ok flag), so the tunnel still comes up, but the server cannot validate
   remotes/ACLs (`server_handler.go:105-148`) nor return an error message
   (`r.Reply(false, msg)`), and `ping`→`pong` (`tunnel_out_ssh.go:21`) is likewise unanswered.
   Needs a `Handler::global_request_unknown(name, data) -> Option<reply payload>` patch.
4. **WS subprotocol.** The Rust server echoes `Sec-WebSocket-Protocol: chisel-v3`
   (via `accept_hdr_async`); gorilla's client accepts it. Non-chisel upgrades are
   refused with an HTTP error. Binary messages carry the SSH byte stream; a plain
   `WsConn` AsyncRead/AsyncWrite adapter (~60 lines) is enough, flushing in `poll_flush`.

Not covered: server-initiated channels / reverse tunnels, authfile users and ACL,
UDP, SOCKS, fingerprint stability across restarts (`--key`), wss://.
