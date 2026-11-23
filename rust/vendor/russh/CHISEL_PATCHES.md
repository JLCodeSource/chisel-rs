# Chisel patches to russh

Base: russh **0.65.4** (crates.io, unmodified), minus `examples/` and `benches/`
(and their `[[example]]`/`[[bench]]` entries in `Cargo.toml`). This is the single
russh used by every chisel-rs crate (`rust/` workspace and both spikes).

Every chisel change is listed below with the test that drives it, so each can be
upstreamed on its own. Patched sites are marked `CHISEL PATCH` in the source.

## Patches

### 1. Banner `SSH-chisel-v3-` (`src/ssh_read.rs`)
chisel's Go server/client send `SSH-chisel-v3-server` / `SSH-chisel-v3-client`; stock russh
only accepts `SSH-2.0-` / `SSH-1.99-` and fails the handshake. Both prefixes of
the chisel dialect are accepted. Test: `ssh_read::tests::test_ssh_id_chisel_v3`.

### 2. Server hook for unknown channel types, keeping the extra data
(`src/parsing.rs`, `src/server/encrypted.rs`, `src/server/mod.rs`, `src/client/encrypted.rs`)
chisel opens channel type `chisel` whose extra data is the raw remote string.
Stock russh drops the data and answers `SSH_OPEN_UNKNOWN_CHANNEL_TYPE`.
- `ChannelType::Unknown { typ, data }` keeps the raw bytes after the channel-open header.
- New `server::Handler::channel_open_unknown(channel, typ, data, reply, session)`;
  default rejects with `UnknownChannelType` (stock behaviour).

Test: `spikes/rust-server/tests/go_client.rs` (stock Go chisel client -> russh server -> echo).

### 3. Server hook for unknown global requests with a reply payload
(`src/server/encrypted.rs`, `src/server/session.rs`, `src/server/mod.rs`)
Stock russh answers any unknown global request with a bare `REQUEST_FAILURE`.
chisel's `config` handshake needs success/failure *with a payload* (the failure
payload is the error text, `server_handler.go:105`), and `ping` must be answered
with `pong` (`tunnel_out_ssh.go:21`).
- New `server::GlobalRequestReply::{Success(Vec<u8>), Failure(Vec<u8>)}`.
- New `server::Handler::global_request_unknown(name, data, session)`; default is an
  empty `Failure` (stock behaviour). `data` is the raw request payload.
- New `Session::request_success_with(&[u8])` / `request_failure_with(&[u8])`.

Tests: `spikes/rust-server/tests/go_client.rs`
`go_client_receives_config_error_text_from_rust_server`,
`go_client_keepalive_pings_reach_rust_server` (stock Go client).

### 4. Server-initiated custom channels (`server::Handle::channel_open_custom`)
(`src/server/session.rs`)
chisel reverse tunnels (`R:` remotes) have the *server* open `chisel` channels to the
client, with the destination as extra data (`tunnel_in_proxy.go:174`). Stock russh only
opens session/x11/forwarded-tcpip/... channels from the server.
- New `server::Handle::channel_open_custom(kind, extra) -> Channel<Msg>` and
  `server::Session::channel_open_custom(kind, extra) -> ChannelId`.

Test: `spikes/rust-server/tests/go_client.rs`
`rust_server_opens_chisel_channels_to_go_client_for_reverse_remote` (stock Go client).
