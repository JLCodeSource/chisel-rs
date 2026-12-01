# Performance: Rust vs Go

Benchmarks run only on a GitHub-hosted runner (an unloaded, standard box), never on the shared laptop and never on pull requests. The harness is `conformance/cmd/bench` (see its README); the **Bench** workflow runs it on `workflow_dispatch`, weekly, and on `v*` tags, and puts the median/p95 table and the Rust/Go ratio in the job summary and a `bench-results` artifact.

## Results

None recorded yet: the first run is a manual dispatch after this lands. Paste the summary table of a representative run here, with the run link and date, and file a bead for any metric where `rust-rust` is worse than `go-go` by more than 10%.

Upstream's original single-sample numbers are kept, marked historical, in `test/bench/perf.md`.
