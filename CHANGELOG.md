# Changelog

This is the changelog of chisel-rs, the Rust port. The history of the upstream Go project it ports is in the README's upstream section.

## [0.1.0] - 2026-12-02

First release of the Rust port: a `chisel` binary that is wire-compatible with [jpillora/chisel](https://github.com/jpillora/chisel) (protocol `chisel-v3`). A Rust client talks to a Go server and a Go client talks to a Rust server.

### What it delivers

- **Client and server** with the Go original's subcommands and flags: forward and reverse remotes (`R:`), TCP and UDP, SOCKS5 (forward and reverse), stdio remotes, TLS (certificate files, mutual TLS with `--tls-ca`, and `--tls-domain` via ACME), `--authfile` with live reload and per-remote ACLs, `--backend` reverse proxy, keepalive and reconnect backoff, `--proxy` (HTTP CONNECT and SOCKS), `--header`, `--hostname`, `--sni`, `--pid`, fingerprints and key files, graceful shutdown on signals.
- **Conformance parity**: one black-box suite run against the Go and Rust binaries passes 258/258 in all four client-server combinations (Go-Go, Rust-Go, Go-Rust, Rust-Rust), and `docs/behaviour.md` lists 113 observable behaviours with none uncovered. The README's Status section is generated from the expectations files and checked in CI.
- **crates.io**: `cargo install chisel-rs` installs the `chisel` binary. It pulls in the internal library crates `chisel-rs-core`, `-tunnel`, `-client` and `-server`, which have no stable API, and `chisel-rs-russh`, the patched russh fork (`vendor/russh/CHISEL_PATCHES.md`). See [docs/publishing.md](docs/publishing.md).
- **Platforms**: release archives for Linux x86_64 and aarch64 (glibc and static musl), macOS x86_64 and aarch64, and Windows x86_64, each with a `SHA256SUMS` file (`.github/workflows/release.yml`). The workspace is built and tested on Linux, macOS and Windows in CI.
- **Performance** (one Bench run on a GitHub-hosted runner, indicative only; [docs/perf.md](docs/perf.md)). Rust-Rust against Go-Go, median: 1.8 to 2.1 times the throughput (1 to 100 MB), 0.54 times the connect time, 0.73 times the server CPU, 0.33 times the client CPU, and less memory; latency is level. A Go client against the Rust server matches Go-Go's throughput (0.96 to 0.99) and client CPU.

### Known limits

- **go-rust connect time**: a Go client connects to the Rust server about 0.5 ms (10%) slower than to a Go server; throughput and CPU are at parity. Tracked in bead crs-li4.
- **Windows and macOS conformance**: the conformance suite itself only runs on Linux; those platforms are covered by the Rust unit and integration tests (crs-82p). On Windows there are no SIGUSR2 or SIGHUP equivalents, and a few error messages carry the platform's own wording.
- **Not observable, so not compared** (`docs/behaviour.md`, rows marked `n/a`): the TLS version and cipher policy (rustls defaults, not Go's; [decision 0003](docs/decisions/0003-tls-policy-and-wire-form-not-observable.md)); constant-time password comparison; `CHISEL_SSH_TIMEOUT`, which Go sets but never applies; the `pprof` build tag.
- **Version string**: an unstamped build from a git checkout reports `0.0.0-src`, as an unstamped Go build does. `cargo install chisel-rs` reports the crate version, as `go install pkg@version` reports the module version; release archives are stamped with the tag.
- **SIGUSR2 stats** keep Go's wording, but report the Rust process's live tasks and resident memory in place of goroutines and heap.
