# Performance: Rust vs Go

Benchmarks run only on a GitHub-hosted runner (an unloaded, standard box), never on the shared laptop and never on pull requests. The harness is `conformance/cmd/bench` (see its README); the **Bench** workflow runs it on `workflow_dispatch`, weekly, and on `v*` tags, and puts the median/p95 table and the Rust/Go ratio in the job summary and a `bench-results` artifact.

## Results

[Run 46793938160](https://github.com/JLCodeSource/chisel-rs/actions/runs/46793938160), a manual dispatch of the Bench workflow on `main` at commit `1de2c08`, 2026-12-02: 7 iterations, cells are median (p95). The last column is rust-rust / go-go median: **lower is better except for throughput**, where higher is better. Treat it as indicative: one run, on a shared hosted runner.

| Metric | Unit | go-go | rust-go | go-rust | rust-rust | Rust/Go |
|---|---|---:|---:|---:|---:|---:|
| connect_ms | ms | 5.10 (5.20) | 2.74 (2.84) | 5.47 (5.70) | 2.69 (2.78) | 0.53x |
| latency_median_ms | ms | 0.14 (0.15) | 0.15 (0.15) | 0.15 (0.16) | 0.15 (0.16) | 1.04x |
| latency_p95_ms | ms | 0.18 (0.19) | 0.19 (0.19) | 0.20 (0.21) | 0.19 (0.20) | 1.05x |
| throughput_1MB_MBps | MB/s | 338 (354) | 660 (716) | 265 (280) | 651 (683) | 1.93x |
| throughput_10MB_MBps | MB/s | 589 (619) | 1000 (1195) | 515 (526) | 901 (1060) | 1.53x |
| throughput_100MB_MBps | MB/s | 650 (659) | 1232 (1403) | 538 (545) | 1353 (1415) | 2.08x |
| concurrent_total_ms | ms | 17.6 (19.6) | 11.4 (14.0) | 17.3 (18.4) | 10.2 (10.8) | 0.58x |
| server_cpu_s | s | 0.17 (0.18) | 0.14 (0.14) | 0.17 (0.17) | 0.13 (0.14) | 0.74x |
| client_cpu_s | s | 0.40 (0.41) | 0.13 (0.14) | 0.48 (0.49) | 0.13 (0.14) | 0.32x |
| server_rss_mb | MB | 20.2 (20.4) | 20.3 (20.4) | 17.1 (19.3) | 17.6 (19.1) | 0.87x |
| client_rss_mb | MB | 22.9 (26.0) | 18.7 (19.3) | 23.3 (26.4) | 18.7 (19.5) | 0.82x |

Reading it: with the Rust client or server on both ends, throughput is 1.5 to 2.1 times Go's and the processes use less CPU and memory; latency is level (within 5%). **go-rust** (the Go client against the Rust server) reaches only 0.78 to 0.87 of go-go's throughput; that gap is tracked in bead crs-0yi.

Upstream's original single-sample numbers are kept, marked historical, in [`upstream/chisel/test/bench/perf.md`](../upstream/chisel/test/bench/perf.md).
