# Go coverage gap report

`make coverage` (repo root) builds the Go chisel with `go build -cover -coverpkg=./...`,
runs the conformance suite against it (go-go combo, `GOCOVERDIR` set) and writes:

| File | Content |
|---|---|
| `report.md` | per-package coverage and every never-executed function in the user-facing packages |
| `percent.txt`, `func.txt` | raw `go tool covdata percent` / `func` output |
| `coverage.out` | text profile, for `go tool cover -html=conformance/coverage/coverage.out` |

Only this README is committed; the rest is generated (CI uploads it as the `go-coverage` artifact
of the Conformance workflow). The command fails if a user-facing package (`main`, `client`,
`server`, `share/tunnel`, `share/settings`) has no coverage data at all, which means collection
broke. The logic lives in `conformance/covreport` (unit-tested); `cmd/coverage` is the thin runner.

Caveat: a process killed by an unhandled signal (SIGKILL) writes no counters. chisel handles
SIGINT/SIGTERM gracefully, and the harness stops every process with SIGTERM before any SIGKILL
(`stopGroup` in `harness/proc.go`). A stdio client also has its stdin closed, because Go's
`runStdio` only sees the cancel between pipes; until crs-i0t it was SIGKILLed, so `runStdio`
read 0%. `cmd/coverage`'s `TestStdioRemoteCountsRunStdio` guards this.

## Gap cross-reference

Snapshot of the 0%-covered functions in the user-facing packages (total statement coverage 85.4%,
`share/tunnel` 87.4%), mapped to `docs/behaviour.md` items. Each was checked against the suite
(crs-i0t): none is a function a test drives whose counters were lost.

| Uncovered code | Why |
|---|---|
| `main.go` `optsTagValue` | used only by Go's own `main_test.go` |
| `server_listen.go` `tlsLetsEncrypt` | B-082: needs the network; `TestTLSDomainWithKeyCertIsFatal` stops before it |
| `settings` `EnvBool` | B-165: dead code, n/a |
| `server.go` `Run`, `Start`, `Close`, `GetFingerprint`, `AddUser`, `DeleteUser`, `ResetUsers`; `client.go` `Run`, `Ready`; `settings` `Users.Del` and `tunnel.go` `Tunnel.Ready` (reached only through them) | the Go embedding API, below |

### The Go embedding API

`server.Server.Run/Start/Close/GetFingerprint/AddUser/DeleteUser/ResetUsers` and
`client.Client.Run/Ready` are Go's library API. The CLI calls other entry points, so the black-box
suite can never reach them; Go importers and the root `test/e2e` suite use them. `docs/behaviour.md`
catalogues each one against the `chisel_rs` method that stands for it (crs-mkj), which the Rust
crate's own tests cover.

The report only lists functions at 0%. Partially covered functions can hide untested branches;
that needs line-level analysis (`coverage.out`).
