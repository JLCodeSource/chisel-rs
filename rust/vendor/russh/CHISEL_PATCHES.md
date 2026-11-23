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
