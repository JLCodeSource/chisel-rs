# Publishing to crates.io

chisel-rs ships on crates.io as six crates. `cargo install chisel-rs` installs the `chisel` binary.

| Crate | Directory | Licence | What it is |
| ----- | --------- | ------- | ---------- |
| `chisel-rs-russh` | `vendor/russh` | Apache-2.0 | patched fork of russh 0.65.4 ([CHISEL_PATCHES.md](../vendor/russh/CHISEL_PATCHES.md)); its lib is still `russh` |
| `chisel-rs-core` | `crates/core` | MIT | internal building block, no stable API |
| `chisel-rs-tunnel` | `crates/tunnel` | MIT | internal building block, no stable API |
| `chisel-rs-client` | `crates/client` | MIT | internal building block, no stable API |
| `chisel-rs-server` | `crates/server` | MIT | internal building block, no stable API |
| `chisel-rs` | `crates/cli` | MIT | the `chisel` binary |

The name `chisel` on crates.io belongs to an unrelated crate. Inside the workspace the
libraries keep their old dependency keys (`chisel-core = { package = "chisel-rs-core", … }`
in the root `Cargo.toml`), so the code still says `use chisel_core::…` and `use russh::…`.
`scripts/test_crate_publishing.py` guards the names, the metadata, `publish = true` and the
versions on path dependencies.

## Publishing a release

Only the maintainer publishes, from their own crates.io account. Agents never run
`cargo publish` or `cargo login`, and never handle a crates.io token.

From a clean checkout of the release tag (`cargo publish` refuses a dirty tree), logged in
with `cargo login`, publish in dependency order:

```sh
cargo publish --manifest-path vendor/russh/Cargo.toml
cargo publish -p chisel-rs-core
cargo publish -p chisel-rs-tunnel
cargo publish -p chisel-rs-client
cargo publish -p chisel-rs-server
cargo publish -p chisel-rs
```

Each `cargo publish` waits until the crate is visible in the index before it returns, so
the next one resolves it. crates.io rate-limits brand-new crate names: if a publish is
refused with HTTP 429, wait the time it names and rerun that command and the ones after it.

`chisel-rs-russh` is only republished when `vendor/russh` changes. It is not a workspace
member, so `cargo publish --workspace` does not cover it.

## Bumping versions

- Our crates share `version` in `[workspace.package]` of the root `Cargo.toml`. Bump it and
  the `version = "…"` of the four `chisel-*` entries in `[workspace.dependencies]` together
  (the guard checks that they match).
- `chisel-rs-russh` has its own version in `vendor/russh/Cargo.toml`, matched by the `russh`
  entry in `[workspace.dependencies]`. It starts at russh's 0.65.4. A republish with new
  patches on the same base needs a new version.

## Dry run

These never upload:

```sh
# chisel-rs-russh: all its dependencies are on crates.io, so this fully verifies it.
cargo publish --dry-run --manifest-path vendor/russh/Cargo.toml

# The workspace crates need chisel-rs-russh from crates.io. Before it is published,
# overlay the local copy. cargo then packages and verifies the five crates in order,
# against each other's .crate files.
cargo package --workspace --config 'patch.crates-io.chisel-rs-russh.path="vendor/russh"'

# What goes into each package.
cargo package --list -p chisel-rs
```

Once `chisel-rs-russh` is on crates.io, `cargo publish --dry-run --workspace` works without
the overlay.

## What `chisel --version` reports

- A crates.io build (`cargo install chisel-rs`) reports the crate version, e.g. `0.1.0`, as
  Go's `go install pkg@version` reports the module version (B-002 in
  [behaviour.md](behaviour.md)). chisel-rs-core's `build.rs` spots a packaged crate by the
  `.cargo_vcs_info.json` that cargo writes into every `.crate` it packages from a git
  checkout (src/build_version.rs). Publish from the release tag's checkout, as above, so
  the marker is there.
- A build from a git checkout reports `0.0.0-src`, like an unstamped Go build. The
  conformance suite and the tests rely on that.
- `CHISEL_BUILD_VERSION` set at compile time wins over both. The release archives use it.

To check a packaged build before publishing, build `chisel` from the unpacked `.crate`
files that `cargo package --workspace` leaves in `target/package/`, with each `chisel-rs-*`
patched to its unpacked directory. It prints the crate version.
