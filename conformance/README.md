# conformance

Black-box e2e suite for chisel. It drives binaries only (never imports chisel
packages), so the same tests run against the Go and Rust implementations.

## Running

    cd conformance && go test ./...

## Environment variables

- `CHISEL_SERVER_BIN`: path to the binary used as the server.
- `CHISEL_CLIENT_BIN`: path to the binary used as the client.

If unset, the Go chisel is built from the repo root once per test run.

## Harness (`harness/`)

`FreePort`, `Spawn` (log capture, dumped on failure, process-group teardown via
`t.Cleanup`), `Proc.WaitLog`, `WaitPort`, `StartEcho`, `StartHTTP`,
`AssertRoundTrip`, `AssertTunnel`, `ServerBin`/`ClientBin`, `ParseTags`,
`StartServerEnv`/`StartClientEnv` (extra env), `SpawnServer`/`SpawnClient` (no
wait, for processes expected to fail), `Proc.WaitExit`, `Server.Fingerprint`,
`KeyGen`, `LegacyFingerprint`, `DialSSH` + `SendConfig` (raw websocket+SSH peer).

## Tags

Every test carries a comment directly above it:

    // conformance:tags mvp
    func TestX(t *testing.T) {}

Valid tags (space separated): `mvp`, `viable`, `parity`. Tooling parses these
with `harness.ParseTags`; unknown tags are an error.

## Matrix

    make conformance        # from the repo root

Builds Go chisel (and `rust/` via `cargo build --release` if it exists), then
runs the suite for `go-go`, `rust-go`, `go-rust`, `rust-rust` (client-server)
and writes `go test -json` output to `conformance/results/<combo>.json`
(gitignored). A missing Rust binary makes every test in those combos fail; it
never crashes the runner. Exit status is non-zero only if `go-go` fails.
