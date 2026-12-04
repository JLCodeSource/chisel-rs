# Conformance on macOS and Windows

The four-combo conformance matrix (conformance/, `make ratchet`) gates pull requests on **Linux**.
It also runs on GitHub-hosted **macos-latest** and **windows-latest** (bead crs-82p), each with
its own ratchet, in `.github/workflows/conformance-platforms.yml`.

## How the lanes work

- `CONFORMANCE_OS=macos` or `windows` selects a platform lane (`conformance/matrix`). The lane
  expects **the Linux list minus that platform's exclusions**: `conformance/expectations/<combo>.txt`
  minus `conformance/expectations/<os>/<combo>.exclude`. Its results go to
  `conformance/results/<os>/`. The variable is not called `OS`, because Windows sets
  `OS=Windows_NT` itself. Unset means Linux, which is the gate and has no exclusions.
- So **a new test is expected on every platform as soon as it joins the Linux list.** If it
  fails on one, that platform's lane reports a regression, and the fix is a bug fix or an
  exclusion with its reason in the tables below.
- Each lane builds both binaries on its own OS (`chisel-go.exe` and `chisel.exe` on Windows),
  runs every test twice (`COUNT=2`), then its ratchet. A regression fails the lane, as on Linux.
  An excluded test that passes also fails it, with `remove it from expectations/<os>/<combo>.exclude`.
- The `.exclude` files are sorted, with a `#` header, like every expectations file. Tests guard
  that each exclusion names a test the Linux list expects, and that it is named in this document
  under its platform. `make ratchet-update` does not apply to a platform lane (it refuses); edit
  the `.exclude` file instead.
- Benchmarks are unaffected (they stay Linux-only, in bench.yml).

## When they run, and why they don't gate every pull request

**Nightly, on every push to `main`, by hand, and on pull requests that change the workflow or a
platform's expectations.** Not on every pull request:

- **Linux defines parity.** Go chisel's behaviour, and our port of it, is pinned by the Linux
  ratchet. The platform lanes catch platform bugs in our Rust (or in the harness), which are rare
  next to the per-PR changes the Linux gate catches.
- **Cost and noise.** Each lane builds Go and a release Rust binary and runs about 1,100 tests
  (4 combos, twice) on runners that are slower than Linux's. Windows in particular is sensitive
  to timing and to background services. Blocking every pull request on them would slow every
  bead and turn rare flakes into blocked merges for work they cannot affect.
- **Fast enough feedback.** A push to `main` runs both lanes straight after a merge, and the
  nightly run catches drift (new runner images, new Go or Rust releases). A red platform lane
  gets a bead, like any regression.

Revisit this once the lanes have been green for a few weeks: they could then gate pull requests
that touch `crates/`, `vendor/` or `conformance/`.

### What does gate every pull request: it still compiles there

A Unix-only call in a file without build constraints breaks the macOS or Windows build, and the
non-gating lanes would only see it after the merge. That happened once: PR 151 put
`syscall.Flock` in an untagged harness file, and main's Windows harness stopped compiling until
PR 153. So the Linux checks also prove the code still compiles for the other platforms:

- **Go:** `scripts/cross-vet` (or `make cross-vet`) runs `GOOS=windows go vet ./...` and
  `GOOS=darwin go vet ./...` in `conformance/` and `upstream/chisel/`, test files included. The
  `unit` job of `conformance.yml` runs it on every pull request; it takes seconds. It reports
  every failing OS and module (`FAIL GOOS=windows <dir>`) before failing. Put platform-specific
  code in a `_unix.go`/`_windows.go` file or behind a `//go:build` line, as the harness does.
- **Rust:** the `build, clippy, test (windows-latest)` and `(macos-latest)` jobs of `rust.yml`
  already build the workspace on both platforms for every pull request that touches the Rust code,
  so no cross-check is needed there.

## Tests not expected on a platform, and why

These are the platforms' `.exclude` files, the only differences from the Linux lists. Each test is
either skipped there with a specific reason in the test, or behaves differently because Go itself
(the reference) does, or hits a Rust bug with a bead.

### macOS

| Test | Combos | Why |
|---|---|---|
| `TestRemoteLocalHostDefaultsToAllInterfaces`, `TestReverseLocalHostOverride` | all | **Skipped** by `harness.RequireSecondLoopback`, which probes by listening, not by OS name: macOS configures only `127.0.0.1` on `lo0`, so `127.0.0.2` is not a local address (Linux routes all of `127.0.0.0/8`). |
| `TestTLSClientTrustsSystemRootsViaSSLCertFile` | go-go, go-rust (a **Go** client) | Go's own platform behaviour: on darwin, `crypto/x509` verifies with the system keychain and does not read `SSL_CERT_FILE`. The Rust client honours it, and passes in rust-go and rust-rust. |

### Windows

| Test(s) | Combos | Why |
|---|---|---|
| `TestClientSIGHUPCutsBackoffShort`, `TestClientSIGINTExitsZero`, `TestClientSIGTERMExitsZero`, `TestClientStatsSignalLogsStats`, `TestServerSIGINTExitsZero`, `TestServerSIGTERMClosesClientTunnels`, `TestServerSIGTERMExitsZero`, `TestServerSecondSignalForcesExit`, `TestServerStatsSignalLogsStats`, and the tests that stop a process with SIGTERM to read its shutdown logs (`TestQuietOmitsTunnelDebugLines`, `TestServerLogsSessionClose`, `TestServerVerboseLogsTunnelLines`, `TestShutdownGraceBoundsInFlightRequests`, `TestVerboseLogsReverseTunnelLines`) | all | **Skipped** by `harness.Proc.Signal`. POSIX signals cannot be sent to another process on Windows (Go's `os.Process.Signal` supports only Kill there), and chisel's Windows shutdown path is a console Ctrl-C, which a separate test process cannot deliver. |
| `TestAuthFileReloadRenameOver`, `TestAuthFileReloadSymlinkSwap` | all | **Skipped** on Windows: they replace the authfile by renaming over it, and Windows refuses to rename over a file another process may have open ("Access is denied"), so the swap is racy (RenameOver) or always fails (the `..data` symlink swap). |
| `TestClientPidFile`, `TestServerPidFile`, `TestKeygenWritesKeyFileMode0600` | all | No POSIX file modes: Windows reports `-rw-rw-rw-`. |
| `TestTLSServerMissingCAIsFatal`, `TestTLSServerMissingCertFileIsFatal` | all | Error wording: Windows says "The system cannot find the file specified", where the test pins POSIX's "no such file". |
| `TestClientLogsStreamErrorWhenTheTargetRefuses`, `TestBackendUnreachableIsBadGatewayAndLogged`, `TestStdioClientLogsStreamErrorPerPass` | go-rust, rust-rust (a **Rust** server dials) | Rust bug crs-p3ep: Go's dial error on Windows is `connectex: No connection could be made…`; the Rust exit side still words it `connect: no connection could be made…`. The tests take the expected text from a Go dial on the platform (`refusedDial`), so the Go server passes. |
| `TestBackendHangupBeforeAnswerIsBadGatewayAndLogged` | go-rust, rust-rust (a **Rust** server reads from the backend) | The same Rust bug, crs-p3ep, on the read side: Go words a reset read on Windows `wsarecv: An existing connection was forcibly closed…`, and the Rust server still says `read: an existing connection…`. The test takes the expected text from a Go read on the platform (`resetRead`), so the Go server passes. |
| `TestServerLogsStreamErrorWhenTheReverseTargetRefuses` | rust-go, rust-rust (a **Rust** client dials the reverse target) | The same Rust bug, crs-p3ep, on the client's exit side. |
| `TestClientLogsConnectionErrorOnReset` | all | Error wording for a reset connection (`wsarecv: An existing connection was forcibly closed…` rather than ECONNRESET's text). |
| `TestClientBindFailureNamesTheProxy`, `TestClientDuplicateLocalPortFails` | all | Bind errors: Windows words "address already in use" differently, and its bind rules for a port already held differ from POSIX's. |
| `TestSocksUDPDisconnectClosesControl` | all | Windows ends the SOCKS control connection with a reset (`forcibly closed by the remote host`) where POSIX sees a clean close. |
| `TestTLSClientTrustsSystemRootsViaSSLCertFile` | go-go, go-rust (a **Go** client) | As on macOS: Go on Windows verifies with the system certificate store and ignores `SSL_CERT_FILE`. The Rust client passes. |

When a Rust bug above is fixed, its bead removes the tests from that OS's `.exclude` files.

The Windows lane does not run upstream's own Go unit tests (`upstream/chisel`, `go test ./...`).
Their Windows failures are tracked separately in pf-qh3k, and upstream's behaviour is never
changed here.

## Running a lane locally

A lane needs its OS: on a Mac, `CONFORMANCE_OS=macos make ratchet`. On Windows, run the same
from Git Bash with Go and Rust installed. On Linux, `CONFORMANCE_OS` would hold Linux results to
another platform's exclusions, so don't use it there. The CI artifacts (`conformance-results-<os>`, kept 14 days)
hold every run's JSON results.
