# 0001: SSH library for the Rust port

Status: accepted (spike crs-7lg.2). Evidence: `spikes/rust-client` (integration
test `tests/go_server.rs`, green against a stock Go server built from the repo root).

## Verdict

**KEEP russh, but not unmodified.** Stock russh 0.54.5 cannot speak chisel's
dialect. Three gaps were found; all were closed with a small patch (~100 lines,
vendored at `spikes/rust-client/vendor/russh`). The production port must either
carry a fork or upstream these changes. Replacing russh would mean writing a
transport/kex/cipher stack, which is far more work than the patch.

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
