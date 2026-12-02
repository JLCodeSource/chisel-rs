# Performance: Rust vs Go

Benchmarks run only on a GitHub-hosted runner (an unloaded, standard box), never on the shared laptop and never on pull requests. The harness is `conformance/cmd/bench` (see its README); the **Bench** workflow runs it on `workflow_dispatch`, weekly, and on `v*` tags, and puts the median/p95 table and the Rust/Go ratio in the job summary and a `bench-results` artifact.

## Results

[Run 46804292139](https://github.com/JLCodeSource/chisel-rs/actions/runs/46804292139), a manual dispatch of the Bench workflow on `main` at commit `fd34459`, 2026-12-02: 7 iterations, cells are median (p95). The last column is rust-rust / go-go median: **lower is better except for throughput**, where higher is better. Treat it as indicative: one run, on a shared hosted runner.

| Metric | Unit | go-go | rust-go | go-rust | rust-rust | Rust/Go |
|---|---|---:|---:|---:|---:|---:|
| connect_ms | ms | 4.95 (5.21) | 2.75 (2.80) | 5.47 (5.58) | 2.66 (2.72) | 0.54x |
| latency_median_ms | ms | 0.14 (0.14) | 0.14 (0.14) | 0.15 (0.15) | 0.14 (0.14) | 1.03x |
| latency_p95_ms | ms | 0.17 (0.18) | 0.18 (0.18) | 0.19 (0.20) | 0.18 (0.18) | 1.05x |
| throughput_1MB_MBps | MB/s | 332 (346) | 676 (821) | 328 (342) | 613 (697) | 1.85x |
| throughput_10MB_MBps | MB/s | 611 (626) | 1035 (1208) | 587 (596) | 1127 (1179) | 1.84x |
| throughput_100MB_MBps | MB/s | 656 (668) | 1203 (1258) | 651 (660) | 1367 (1421) | 2.08x |
| concurrent_total_ms | ms | 16.7 (18.0) | 12.1 (13.1) | 15.8 (16.9) | 10.1 (10.9) | 0.61x |
| server_cpu_s | s | 0.17 (0.18) | 0.14 (0.14) | 0.16 (0.16) | 0.12 (0.13) | 0.73x |
| client_cpu_s | s | 0.39 (0.40) | 0.15 (0.16) | 0.40 (0.40) | 0.13 (0.13) | 0.33x |
| server_rss_mb | MB | 20.3 (20.6) | 20.4 (20.6) | 16.9 (17.7) | 18.6 (19.3) | 0.92x |
| client_rss_mb | MB | 24.0 (25.2) | 15.3 (16.3) | 24.2 (25.5) | 16.6 (17.3) | 0.69x |

The same run also compares **go-rust** (a Go client against the Rust server) with go-go. Median ratio, with the range of the 7 go-rust iterations over the go-go median:

| Metric | go-rust / go-go |
|---|---|
| throughput 1 / 10 / 100 MB | 0.99 (0.88-1.04) / 0.96 (0.89-0.98) / 0.99 (0.98-1.01) |
| connect_ms | 1.10 (1.07-1.13) |
| latency median / p95 | 1.08 / 1.11 |
| client_cpu_s / server_cpu_s | 1.02 / 0.92 |

Reading it: with the Rust client or server on both ends, throughput is 1.8 to 2.1 times Go's and the processes use less CPU and memory; latency is level (within 5%). A Go client against the Rust server now matches go-go's throughput (0.96 to 0.99 here, 0.95 to 1.03 over the three confirming runs in PR 93) with the same client CPU; it connects about 0.5 ms slower (bead crs-li4).

Upstream's original single-sample numbers are kept, marked historical, in [`upstream/chisel/test/bench/perf.md`](../upstream/chisel/test/bench/perf.md).
