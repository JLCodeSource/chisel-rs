# Conformance on macOS and Windows

The four-combo conformance matrix (conformance/, `make ratchet`) gates pull requests on **Linux**.
It also runs on GitHub-hosted **macos-latest** and **windows-latest** (bead crs-82p), each with
its own ratchet, in `.github/workflows/conformance-platforms.yml`.

## How the lanes work

- `CONFORMANCE_OS=macos` or `windows` selects a platform lane (`conformance/matrix`): it uses
  expectations from `conformance/expectations/<os>/<combo>.txt` and writes results to
  `conformance/results/<os>/`. The variable is not called `OS`, because Windows sets
  `OS=Windows_NT` itself. Unset means Linux, whose files under `conformance/expectations/` are
  the gate.
- Each lane builds both binaries on its own OS (`chisel-go.exe` and `chisel.exe` on Windows),
  runs every test twice (`COUNT=2`), then that OS's ratchet. A regression, or a stable pass that
  isn't listed, fails the lane, exactly as on Linux.
- The platform expectations follow the same rules as Linux's: sorted, one test per line, and a
  line is only removed by a bead that allows it. They were seeded from the lanes' first runs
  (PR #146), from tests that passed both times.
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

## Tests not expected on a platform, and why

These are the only differences from the Linux lists. Each is either a skip with a specific reason
in the test, or a test left out of that OS's expectations because Go itself (the reference)
behaves differently there.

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
| `TestClientLogsStreamErrorWhenTheTargetRefuses`, `TestServerLogsStreamErrorWhenTheReverseTargetRefuses` | all | Error wording: Go's dial error on Windows is `connectex: No connection could be made…`, where the test pins `connect: connection refused`. |
| `TestClientLogsConnectionErrorOnReset` | all | Error wording for a reset connection (`wsarecv: An existing connection was forcibly closed…` rather than ECONNRESET's text). |
| `TestClientBindFailureNamesTheProxy`, `TestClientDuplicateLocalPortFails` | all | Bind errors: Windows words "address already in use" differently, and its bind rules for a port already held differ from POSIX's. |
| `TestSocksUDPDisconnectClosesControl` | all | Windows ends the SOCKS control connection with a reset (`forcibly closed by the remote host`) where POSIX sees a clean close. |
| `TestTLSClientTrustsSystemRootsViaSSLCertFile` | go-go, go-rust (a **Go** client) | As on macOS: Go on Windows verifies with the system certificate store and ignores `SSL_CERT_FILE`. The Rust client passes. |
| `TestReverseBindFailureRejectsSession`, `TestReverseBindFailureLeavesServerUsable`, `TestReverseBindFailureOneOfManyRejectsAll` | go-rust, rust-rust (a **Rust server**) | **A Rust bug, bead crs-w2b.** Go listens on a dual-stack socket for a wildcard address; the Rust server binds IPv4-only, which Windows allows beside the test's dual-stack holder, so it fails to reject a busy reverse port. The same gap exists on every platform (an IPv6 client is refused by a Rust wildcard listener). |
| `TestSocksUDPRejectsUnassociatedAndMalformedPackets` | rust-go, rust-rust (a **Rust client**) | **A Rust bug, bead crs-k84** (likely `WSAECONNRESET` on a UDP socket ending the relay). |

When a Rust bug above is fixed, its bead adds the tests back to that OS's expectations.

The Windows lane does not run upstream's own Go unit tests (`upstream/chisel`, `go test ./...`).
Their Windows failures are tracked separately in pf-qh3k, and upstream's behaviour is never
changed here.

## Running a lane locally

A lane needs its OS: on a Mac, `CONFORMANCE_OS=macos make ratchet`. On Windows, run the same
from Git Bash with Go and Rust installed. `CONFORMANCE_OS` on Linux would just check Linux results
against another OS's list, so don't. The CI artifacts (`conformance-results-<os>`, kept 14 days)
hold every run's JSON results.
