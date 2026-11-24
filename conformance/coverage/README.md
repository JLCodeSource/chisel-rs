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
SIGINT/SIGTERM gracefully, so the harness's SIGTERM-first teardown normally flushes.

## Gap cross-reference

Snapshot of the 0%-covered functions in the user-facing packages (total statement coverage 51.9%,
`share/tunnel` 25.9%), mapped to `docs/behaviour.md` items. Every row but the last is already an
UNCOVERED item (or partial) in the catalogue and feeds crs-59x.14; nothing here needs a new bead.

| Uncovered code | Catalogue item |
|---|---|
| `main.go` `hasHelpFlag`, `isHelpExit`, `hasRootVersionFlag`, `optsTagValue` | B-001, B-004, B-005 |
| `main.go` `generatePidFile` | B-029 |
| `main.go` `sharedStringFlag.Set`, `setHeader` | B-048 (`--header`) |
| `server_listen.go` `tlsLetsEncrypt` | B-082 |
| `tunnel.go` `keepAlivePing` | B-028, B-044 |
| `tunnel.go` `Tunnel.Ready` | B-137 |
| `tunnel_in_proxy.go` `Proxy.Close` | B-145 (`Closed` log line) |
| `tunnel_in_proxy.go` `runStdio` | B-097 (`TestStdioRemote` exists; see note) |
| `socks*.go`, `socks_udp.go`, `socks_proxy.go` UDP paths | B-106, B-096, B-162, B-163 |
| `tunnel_in_proxy_udp.go`, `tunnel_out_ssh_udp.go`, `udp.go` | B-107, B-163 |
| `settings` `Users.Del`, `UserIndex.watchHit`, `samePath` | B-074 (authfile reload) |
| `settings` `EnvBool` | B-165 (dead code, n/a) |
| `server.go` `Run`, `Start`, `Close`, `GetFingerprint`, `AddUser`, `DeleteUser`, `ResetUsers`; `client.go` `Run`, `Ready` | **not catalogued** |

Note on `runStdio`: `TestStdioRemote` passes yet the function reports 0%, so it likely runs in a
process whose counters are not flushed. Treat that row as unverified until checked.

### Covered by neither the suite nor the catalogue

The Go **embedding API** (`server.Server.Run/Start/Close/GetFingerprint/AddUser/DeleteUser/ResetUsers`,
`client.Client.Run/Ready`). The CLI calls other entry points, so the black-box suite can never
reach these, and `docs/behaviour.md` has no row for them. They are used by Go importers and by the
root `test/e2e` suite only. A Rust port is a binary, not a Go library, so the likely outcome is
a catalogue row marked `n/a`; see the follow-on bead.

The report only lists functions at 0%. Partially covered functions (e.g. `main.main` 56.5%) can
hide untested branches; that needs line-level analysis, also filed as a follow-on.
