# Chisel patches to russh

Base: russh **0.65.4** (crates.io, unmodified), minus `examples/` and `benches/`
(and their `[[example]]`/`[[bench]]` entries in `Cargo.toml`). This is the single
russh used by every chisel-rs crate (`rust/` workspace and both spikes).

Every chisel change is listed below with the test that drives it, so each can be
upstreamed on its own. Patched sites are marked `CHISEL PATCH` in the source.

## Patches

(none yet)
