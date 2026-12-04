# Changelog

This is the changelog of chisel-rs, the Rust port. The history of the upstream Go project it ports is in the README's upstream section.

## [0.2.0] - 2026-12-03

chisel-rs becomes embeddable, keeps its performance lead, and closes more gaps with Go chisel. The wire protocol and the `chisel` command line are unchanged: a v0.2 binary is a drop-in replacement for v0.1, and still interoperates with Go chisel in both directions.

### Embedding API

- **`chisel-rs` is now a library as well as the `chisel` binary** ([decision 0004](docs/decisions/0004-embedding-api.md)). `chisel_rs::server` and `chisel_rs::client` mirror Go's `server` and `client` packages: `Server::new`, `start`, `run`, `wait`, `shutdown`, `close`, `fingerprint`, `add_user`, `delete_user`, `reset_users`; `Client::new`, `start`, `ready`, `wait`, `close`. They run on your tokio runtime and return typed errors.
- **Per-handle logging** (decision 0004, addendum A): each handle has its own `verbose`, and `Config.log` takes a `LogSink` that receives that handle's lines only (`chisel_rs::log`). Without one, a handle writes Go's lines to stderr as before.
- **Features** `server`, `client` and `cli`, all on by default; an embedder can take one side without clap. Crate docs with a Go-to-Rust table and a doctest, and `examples/embed.rs`, which CI runs.
- **Stability:** the `chisel_rs` library API follows semver from 0.2: within 0.2.x, changes are additive. The internal crates (`chisel-rs-core`, `-tunnel`, `-client`, `-server`) still have no stable API; `chisel-rs` pins them to exact versions.
- The `chisel` binary is now built on this API, so the conformance suite tests the library too.

### Go parity

- With `-v`, the server logs every HTTP request like Go's request log.
- An unreachable `--backend` is answered `502 Bad Gateway` and logged as `http: proxy error: …`, as Go does.
- The server advertises only password authentication, as Go's does.
- The config timeout starts after authentication, as in Go.
- The client answers the server's keepalive ping.
- The client gives up dialling a reverse remote's target after `CHISEL_DIAL_TIMEOUT`, as Go's client does.
- Local listening proxies report `Stream error` and close counts like Go.
- A flag value that starts with a dash is never rewritten.
- The `config` handshake JSON is byte-for-byte Go's.
- Wildcard listeners (`0.0.0.0`, an empty host, or `::`) are dual-stack for TCP and UDP, as Go's are: they accept IPv6 and IPv4 clients, and a UDP reply goes back in the client's own family. A port already held by an IPv4-only listener counts as taken on macOS and Windows too.
- On Windows, UDP remotes and SOCKS UDP survive the ICMP-unreachable errors Windows reports on a later receive, and SOCKS UDP drops an oversize datagram that Windows refuses to send, as Go does on each.
- A bracketed host in a remote must be an IPv6 address, as in Go 1.27: `[1.2.3.4]` and `[abc]` are refused with Go's `Invalid host`. Found by fuzzing.

### Performance

- The server reads the HTTP request head without a system call per byte, which closed most of the connect-time gap for Go clients against a Rust server; the SSH key exchange is signed with a key pair prepared once; stdio remotes copy in larger chunks.
- Repeated Bench runs on GitHub-hosted runners, on this release's code ([docs/perf.md](docs/perf.md)): with a chisel-rs client (rust-go and rust-rust), every metric is ahead of Go-Go: 1.6 to 2.2 times the TCP throughput, up to 1.5 times over stdio, about 0.4 times the connect time, and less CPU on both sides. A Go client against the Rust server is at throughput parity (0.94 to 1.09) and uses less server CPU (0.79 to 0.86 times).

### Releases and testing

- Releases publish all six crates to crates.io from the release tag, and every push to `main` dry-runs the packaging against this tree's code only. `chisel-rs-russh` is 0.65.5, adding three russh patches (`vendor/russh/CHISEL_PATCHES.md`).
- The conformance suite grew from 258 to 283 tests, all passing in all four client-server combinations, with a slow lane for the 30 s and 35 s defaults. CI runs every test twice to catch flaky ones, and conformance runs no longer collide over ports.
- The conformance suite also runs on macOS and Windows ([docs/conformance-platforms.md](docs/conformance-platforms.md)), nightly and on every push to `main`, each platform with its own ratchet: it expects the Linux list minus a short list of exclusions, each with its reason. The Linux run still gates every pull request.
- cargo-fuzz targets cover the parsers that take untrusted input (remotes, the config JSON, UDP frames, the HTTP request head, the users file and Go-regex translation) ([docs/fuzzing.md](docs/fuzzing.md)). Pull requests replay the seeds and saved findings; random fuzzing runs weekly and on demand.
- Multi-hop chaining is tested in all four combinations and documented in [docs/chaining.md](docs/chaining.md).
- Design records for v0.3's opt-in extensions are proposed (decisions 0005 to 0011: extension mode, client keys, VPN mode, a QUIC data path, MASQUE, a GUI, dynamic port mappings). None is implemented in 0.2.

### Known limits

- **go-rust connect time**: a Go client connects to a Rust server at 0.87 to 1.10 times Go-Go's connect time, within the run-to-run spread; the metric measures only client start-up (crs-q9y). Throughput and CPU are at parity or better.
- **Windows and macOS conformance**: a few tests are excluded on those platforms ([docs/conformance-platforms.md](docs/conformance-platforms.md)), because the platform itself differs, for Go and Rust alike: on Windows, POSIX signals cannot be sent to another process, there are no POSIX file modes, an authfile cannot be renamed over while open, and error messages carry the platform's own wording; macOS has no `127.0.0.2`. A Go client on either ignores `SSL_CERT_FILE`, which the Rust client honours.
- The other limits of 0.1.0 still apply (TLS policy and other behaviours that are not observable, the version string of an unstamped build, the SIGUSR2 stats).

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
