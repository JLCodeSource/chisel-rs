# bench: Rust vs Go tunnel benchmark

A black-box harness (it only runs the binaries; it imports no chisel
packages). For each of the four combos (`go-go`, `rust-go`, `go-rust`,
`rust-rust`, written client-server) it starts a fresh server and client on
dynamic ports in front of an in-process HTTP backend, and measures through the
tunnel:

| Metric | Meaning |
|---|---|
| `connect_ms` | client start until the local tunnel port accepts a TCP connection, polled every 100 µs. Both clients bind that port before their SSH session is up, so this is client start-up, not the tunnel handshake. Kept for continuity |
| `tunnel_ready_ms` | client start until the first 1 B request round-trips through the tunnel (retried every 100 µs): the SSH session is up end to end, what a user waits for (crs-q9y). It is also the warm-up |
| `latency_median_ms`, `latency_p95_ms` | sequential 1 B-1 KB requests |
| `throughput_<N>MB_MBps` | one transfer of 1, 10, 100 MB |
| `concurrent_total_ms` | 50 simultaneous tunnelled connections, 100 KB each |
| `server_cpu_s`, `client_cpu_s` | user+system CPU of each chisel process (rusage) |
| `server_rss_mb`, `client_rss_mb` | peak RSS of each chisel process |

Trials are interleaved ABAB (a round runs every combo once, the starting combo
rotates each round) for N iterations. Per metric the report gives median and
p95 per combo and the ratio to `go-go`; the **Rust/Go** column is
`rust-rust` / `go-go` (for throughput, below 1 is worse; otherwise above 1 is
worse).

## Chain overhead (`-chain`)

`-chain 1,2,3` measures one implementation (`rust-rust`, or `go-go` without
`-rust`) over chains of one, two and three hops instead of the four combos.
A chain of n hops is n-1 SOCKS hops (a server with `--socks5` and a client
with a `socks` remote, each later client reaching its server through the
previous hop's SOCKS remote, as in `conformance/chain_test.go`
`TestChainThreeHopsTCP`) and then the measured client, which reaches the last
server through the last SOCKS hop and forwards a local port to the backend.
Earlier hops are up end to end before the measured client starts, so
`connect_ms` and `tunnel_ready_ms` are its own set-up through the chain. The
workloads are the combo trial's (no stdio), and `total_cpu_s` is the CPU of
every chisel process in the chain. Variants are named `rust-rust-<n>hop`, run
ABAB like the combos, and every ratio is against `rust-rust-1hop` in the same
run. In CI: the Bench workflow's `chain` input (chain runs are not recorded
in the history). Results: `docs/chaining.md`.

## Run it (CI)

Benchmarks only count on a GitHub-hosted runner, so the real runs are the
**Bench** workflow (`.github/workflows/bench.yml`): trigger it from
*Actions > Bench > Run workflow* (inputs: iterations, regression threshold),
or let the weekly schedule and `v*` release tags do it. It never runs on pull
requests. Read the result in the job summary (the markdown table) or download
the `bench-results` artifact (`bench.json`, `bench.md`). A run stops starting
new rounds after 8 minutes. With a `threshold` (default 0.25) regressions of
`rust-rust` against `go-go` are listed under the table and raised as warnings.

## Smoke run (local)

Only to check the harness works; the numbers from a shared machine mean nothing.

```bash
cd conformance && go run ./cmd/bench -quick -go /path/to/chisel-go -rust "$(cargo metadata --format-version 1 --no-deps | jq -r .target_directory)/release/chisel"
```

A failed trial does not abort the run: it is listed (combo, iteration, metric, error) in a "Failed trials" table and in `errors`/`error_counts` in the JSON, `bench.json`/`bench.md` are always written, and the command exits 1 at the end. Metrics measured before the failure are kept.

Flags: `-combos go-rust,...` (default all four), `-go`/`-rust` (or `CHISEL_GO_BIN`/`CHISEL_RUST_BIN`; with one binary only
the matching combo runs), `-quick`, `-n`, `-budget`, `-threshold`, `-json`, `-md`.
`go test ./cmd/bench` runs the unit tests and a quick smoke run (it uses the
Rust release binary in cargo's target directory (`CARGO_TARGET_DIR`) if it exists).
