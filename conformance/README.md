# conformance

Black-box e2e suite for chisel. It drives binaries only (never imports chisel
packages), so the same tests run against the Go and Rust implementations.

## Running

    cd conformance && go test ./...

The behaviours these tests cover, and the gaps, are catalogued in
[`docs/behaviour.md`](../docs/behaviour.md) (item IDs `B-nnn`, UNCOVERED list).

## Environment variables

- `CHISEL_SERVER_BIN`: path to the binary used as the server.
- `CHISEL_CLIENT_BIN`: path to the binary used as the client.

Slow default-timing tests are opt-in: `SLOW=1 make ratchet` (see [`docs/slow-lane.md`](../docs/slow-lane.md)).
The extension lanes (`EXTENDED=1`, `EXT=1`) are described under "Extension lanes" below.

If unset, the Go chisel is built from the repo root once per test run.

## Expectations files

`expectations/<combo>.txt`: an optional leading `#` header, then one test name
per line in byte order (`LC_ALL=C sort`), no duplicates, trailing newline.
**Insert new names in sorted position, never append at EOF**: concurrent PRs then
touch different lines and merge cleanly. `TestExpectationsFilesAreSortedAndUnique`
enforces this. Lines are only ever added. (No `merge=union` gitattribute: it
silently drops deletions, so a removed line could reappear after a rebase.)

An unlisted test that passes fails the ratchet (`UNEXPECTED PASS`), so a new
test has to be listed in every combo where it passes. `make ratchet-update`
does that for you: it runs every test twice (`COUNT=2`) and inserts each
combo's unlisted passes in sorted position, keeping the header and every
existing line. It only adds a test that passed every run, so a flaky test
(`FLAKY`) is never added, and with results from a single run it adds nothing
and names what it skipped. Review the diff before committing it.

## Harness (`harness/`)

`FreePort`, `Spawn` (log capture, dumped on failure, process-group teardown via
`t.Cleanup`), `Proc.WaitLog`, `WaitPort`, `StartEcho`, `StartHTTP`,
`AssertRoundTrip`, `AssertTunnel`, `ServerBin`/`ClientBin`, `ParseTags`,
`StartServerEnv`/`StartClientEnv` (extra env), `SpawnServer`/`SpawnClient` (no
wait, for processes expected to fail), `Proc.WaitExit`, `Run` (run to completion; split stdout/stderr and exit code), `Server.Fingerprint`,
`KeyGen`, `LegacyFingerprint`, `DialSSH` + `SendConfig`/`TrySendConfig`/`TrySendConfigRaw` (raw websocket+SSH peer), `RequireCombo`/`Extended`/`ClientImpl`/`ServerImpl` (extension suite only),
`SocksConnect`/`SocksDialContext` (minimal SOCKS5 client), `WriteAuthFile`.

## Tags

Every test carries a comment directly above it:

    // conformance:tags mvp
    func TestX(t *testing.T) {}

Valid tags (space separated): `mvp`, `viable`, `parity`. Tooling parses these
with `harness.ParseTags`; unknown tags are an error.

## Matrix

    make conformance        # from the repo root

Builds Go chisel (and the Rust workspace via `cargo build --release` if it exists), then
runs the suite for `go-go`, `rust-go`, `go-rust`, `rust-rust` (client-server)
and writes `go test -json` output to `conformance/results/<combo>.json`
(gitignored). A missing Rust binary makes every test in those combos fail; it
never crashes the runner. Exit status is non-zero only if `go-go` fails.

### Speed

Combos run concurrently, each with its own `CHISEL_PORT_RANGE` (honoured by
`harness.FreePort`, which never hands a port to two running tests and checks it
is free for TCP and UDP on every local address). Without a range, as in a plain
`go test`, FreePort draws from 10000-19999, outside the kernel's ephemeral
range, so no kernel-chosen bind can take a port before chisel binds it. The Rust build is
incremental (`cargo build --release`), so it is reused when nothing changed.

    make ratchet                      # all four combos, gated
    make ratchet COMBO=rust-go        # one or more combos (comma separated)
    make ratchet RUN=TestTLS          # `go test -run` filter; the gate is skipped
    make ratchet-stable               # every test twice (COUNT=2), as CI runs it
    make ratchet-update               # as ratchet-stable, adding new stable passes to the expectations first

### Extension lanes (decision 0005)

chisel-rs's opt-in extensions (`--extended`, [decision 0005](../docs/decisions/0005-extension-mode.md))
have two lanes of their own. Neither can be combined with the other, `SLOW` or a platform lane.

    make ratchet-extended   # EXTENDED=1: the parity suite again, every Rust binary with --extended
    make ratchet-ext        # EXT=1: the extension suite, conformance/ext

- **`EXTENDED=1`** runs this whole parity suite with the Rust binary wrapped in
  `cmd/extshim`, which adds `--extended` right after the subcommand (and on Unix execs the
  binary, so its pid, signals and exit status are unchanged). It gates against the **same**
  `expectations/<combo>.txt`, with results in `results/extended/`. Extension mode facing a
  Go peer, or negotiating an empty set with a Rust one, must change nothing a test can see:
  a test that fails only here is a bug in extension mode.
- **`EXT=1`** runs `conformance/ext` against `expectations/ext/<combo>.txt` (results in
  `results/ext/`). It is the only lane where the matrix exports `CHISEL_CLIENT_IMPL` and
  `CHISEL_SERVER_IMPL`, since these tests pass `--extended` to Rust sides only. The parity
  suite stays implementation-blind: the ratchet fails a `*_test.go` here that reads them or
  passes `--extended`. `go-go.txt` stays empty.
- **Adding an extension test**: see the package doc in [`ext/doc.go`](ext/doc.go). In short:
  bind it to its combo with `harness.RequireCombo`, give Rust sides
  `harness.Extended("rust", …)`, use `ext.Domain` for `--extension-domain`, name it
  `TestExt<Name>…` or `TestExtFallback<Name>…`, and list it in the one
  `expectations/ext/<combo>.txt` it applies to.

CI (`conformance.yml`) runs both: `extended-combo` per combo, gated in the `ratchet` job,
and `ext`, which gates itself.

### Flaky tests

With `COUNT=n` each combo runs every test n times in one `go test` process
(`-count=n`), and the ratchet compares each test's outcomes across the runs.
A test passes only if it passed every run. A test whose outcome differed is
reported as flaky:

- listed in `<combo>.txt`: `REGRESSION <test> (flaky: ...)`, which fails the gate;
- not listed: `FLAKY <test> (not listed; ...)`, a warning only. Don't add it
  until it is stable.

Stable tests get the same verdict as with one run. CI runs `COUNT=2`, which
costs about one extra suite run (~100s) per combo job.

Timings (4 cores, warm build, identical ratchet verdict: all four combos ok):

| | before | after |
|---|---|---|
| `make ratchet` | ~67s (2m59s total incl. a 1m52s cold cargo build) | ~14s |
| `COMBO=rust-go` | n/a | ~10s |
| `COMBO=go-go RUN=TestTLS` | n/a | ~6s |

Readiness/failure timeouts were left unchanged: after parallelising the run is
well under the 3 minute target, and no test needed a shorter wait.
