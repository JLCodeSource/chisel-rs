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
cd conformance && go run ./cmd/bench -quick -go /path/to/chisel-go -rust ../target/release/chisel
```

A failed trial does not abort the run: it is listed (combo, iteration, metric, error) in a "Failed trials" table and in `errors`/`error_counts` in the JSON, `bench.json`/`bench.md` are always written, and the command exits 1 at the end. Metrics measured before the failure are kept.

Flags: `-combos go-rust,...` (default all four), `-go`/`-rust` (or `CHISEL_GO_BIN`/`CHISEL_RUST_BIN`; with one binary only
the matching combo runs), `-quick`, `-n`, `-budget`, `-threshold`, `-json`, `-md`.
`go test ./cmd/bench` runs the unit tests and a quick smoke run (it uses the
Rust binary at `target/release/chisel` if it exists).
