# Fuzzing

chisel-rs parses input it does not control: remote strings from the command line and from
`config` requests, the `config` JSON a server receives, UDP frames from a peer, HTTP request heads
from anyone who connects, authfiles, and Go-syntax regexes inside them. The `fuzz/` crate has one
[cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) (libFuzzer) target for each.

| Target | Input | What must hold |
|---|---|---|
| `remote` | a remote string | never panics; a parsed remote's wire form (`Remote::encode`) parses back to the same remote, except the cases where Go's wire form does not round-trip either (listed on `remote()` in `fuzz/src/lib.rs`, each with its input in `fuzz/regressions/remote/`) |
| `config` | `config` request JSON | never panics; a decoded config survives `encode` then `decode` unchanged |
| `udp_frames` | a UDP channel's gob stream | never panics; the packets read re-encode to a stream that decodes to the same packets |
| `http_head` | first byte: bytes per read (`0` reads as `1`); the rest: what a client sent | never panics; the head ends at the first blank line, and every byte after it reaches the WebSocket layer unchanged, whatever the read size (the reader from PR 105) |
| `authfile` | an authfile (also tried as `--auth user:pass`) | never panics, including access checks against every parsed user |
| `go_regex` | an authfile address pattern | translating from Go syntax, and compiling the result, never panics |

Seeds come from `fixtures/`, the golden data generated from Go (`remotes.json`, `config.json`,
`udp.json`, `users.json`), plus a few typical request heads for `http_head`.

The checks live in `fuzz/src/lib.rs` as plain functions. The `fuzz_targets/` files only hand
them to libFuzzer, so the same checks also run in an ordinary `cargo test`.

## Running locally (a few seconds)

The fuzzers themselves need nightly and cargo-fuzz:

```sh
rustup toolchain install nightly
cargo install cargo-fuzz
cd fuzz
cargo run --example seed                      # writes corpus/<target>/ from fixtures/
cargo +nightly fuzz run http_head -- -max_total_time=10
```

Keep local runs short (seconds): long runs belong on GitHub-hosted runners (below), not on a
shared laptop.

Without nightly, `cargo test` in `fuzz/` replays every seed and every saved crash through every
target on stable. That is what a pull request runs first.

## In CI

`.github/workflows/fuzz.yml`, on GitHub-hosted runners only.

**Pull requests** that touch `crates/core`, `crates/tunnel`, `crates/server`, `vendor/`, `fixtures/`
or `fuzz/` get:

- **a deterministic, blocking check**:
  - the stable replay (`cargo fmt`, `clippy` and `cargo test` in `fuzz/`);
  - then, per target, the instrumented build replaying its seeds and `fuzz/regressions/<target>/`
    once (`-runs=0`). The same inputs give the same result every time.
- **60 seconds of random fuzzing per target, advisory only.** Each random run explores new inputs,
  so a finding has nothing to do with the pull request that happened to run it. A finding does not
  fail the PR: it shows as a warning in the job summary, and the input is uploaded as the
  `fuzz-<target>-crash` artifact (its Base64 is also in the job log).

**Weekly** (Wednesday) and **on demand** (`gh workflow run fuzz.yml -f seconds=600`) runs fuzz each
target for **10 minutes**, and a finding **fails the run**. That's where new findings are meant to
surface, to be triaged as below.

**Nightly** (`sanitizers.yml`), the same seeds and saved findings are replayed once per target
under AddressSanitizer, and Miri runs the parsing modules' unit tests; see
[sanitizers](security/sanitizers.md).

## When a target finds something

A crash is a bug, either in chisel-rs or in the target's property:

1. Reproduce it: `cargo +nightly fuzz run <target> path/to/crash-…` (or, on stable, save it under
   `fuzz/regressions/<target>/` and run `cargo test` in `fuzz/`).
2. Compare with Go (`upstream/chisel`). If chisel-rs differs from Go, that is a bug: fix it with its
   own red/green/refactor commits, like any other.
3. Save the input under `fuzz/regressions/<target>/<what-it-shows>`, so `cargo test` replays it
   from then on.

The first finding is an example of a property that was too strong. `remote` found that a bare
`stdio` parses, but its wire form `stdio:127.0.0.1:` does not (`Missing ports`). Go behaves the same
(`share/settings/remote.go`, `DecodeRemote` and `Encode`), so chisel-rs is at parity. The property
now skips non-SOCKS remotes without a remote port, and `fuzz/regressions/remote/stdio-without-a-port`
keeps the input.

## Adding a target

1. Add a function `pub fn <name>(data: &[u8])` to `fuzz/src/lib.rs`, handle it in `run()` and
   `TARGETS`, and give it seeds in `seeds()`.
2. Add `fuzz/fuzz_targets/<name>.rs` (copy one of the others) and a `[[bin]]` entry in
   `fuzz/Cargo.toml`.
3. Add it to the matrix in `.github/workflows/fuzz.yml`.
4. If the parser is not public, expose it in the crate's hidden `fuzzing` module, behind that
   crate's `fuzzing` feature (as `chisel-rs-core` and `chisel-rs-server` do). These modules are
   not an API.
