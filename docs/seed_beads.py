#!/usr/bin/env python3
"""Seed the chisel-rs bead graph. Run from the repo root after `bd init`.
Each entry: key, type, priority, labels, title, description, acceptance, deps(keys), parent(key)."""
import json, subprocess, sys

TDD = ("Work strictly red/green/refactor: write the failing test first and commit it "
       "(commit message prefix `test:` - red), make it pass with the smallest change "
       "(`feat:`/`fix:` - green), then clean up with tests still green (`refactor:`). "
       "See AGENTS.md.")

B = []
def bead(key, title, desc, acc, deps=(), labels=(), t="task", p=2, parent=None):
    B.append(dict(key=key, title=title, desc=desc, acc=acc, deps=list(deps),
                  labels=list(labels), t=t, p=p, parent=parent))

# ---------------- Epics ----------------
bead("E0", "Phase 0: Foundations & spikes", "Repo layout, CI, protocol spec, de-risking spikes for russh interop.", "All children closed.", t="epic", p=0, labels=["phase-0"])
bead("E1", "Phase 1: Black-box conformance harness", "Language-agnostic e2e suite driving chisel binaries via CHISEL_SERVER_BIN / CHISEL_CLIENT_BIN, run across the {go,rust}x{client,server} matrix with a ratchet.", "Suite passes 100% for go-client x go-server; coverage gap report shows no untested user-facing behaviour.", t="epic", p=0, labels=["phase-1"])
bead("E2", "Phase 2: Rust MVP", "Rust client+server: TCP local forwarding, auth, fingerprint, plain WebSocket, interoperable with Go in all 4 matrix combos.", "MVP-tagged conformance tests green in all 4 combos.", t="epic", p=1, labels=["phase-2"])
bead("E3", "Phase 3: Viable product", "TLS, reverse tunnels, SOCKS5, stdio, keepalive/reconnect, proxies, backend, authfile reload, release binaries.", "Viable-tagged conformance tests green in all 4 combos; release artifacts published.", t="epic", p=2, labels=["phase-3"])
bead("E4", "Phase 4: Feature parity", "UDP, SOCKS UDP, ACLs, Let's Encrypt, every flag/env var in the behaviour catalogue.", "Entire conformance suite green in all 4 combos (expectation files == full suite).", t="epic", p=2, labels=["phase-4"])
bead("E5", "Phase 5: Hardening", "Performance, fuzzing, cross-platform releases, upstream sync.", "All children closed.", t="epic", p=3, labels=["phase-5"])

# ---------------- Phase 0 ----------------
bead("R1", "Write docs/protocol.md: chisel-v3 wire protocol spec from Go source",
 "Read the Go source (share/, client/, server/) and document the wire contract precisely: HTTP/WebSocket upgrade (path, headers, subprotocol `chisel-v3`, non-WS fallthrough to --backend), SSH handshake (client version string, auth method, host key types, fingerprint format/check), the `config` global request (JSON schema of settings.Config, reply semantics, version mismatch handling in server_handler.go), channel types (`chisel` + extra data = destination string, how UDP/socks/stdio destinations are encoded), keepalive `ping` requests, UDP packet framing (verify whether encoding/gob is used and document exact bytes), error/reject strings. Cite file:line for every claim. Doc only, no code.",
 "docs/protocol.md exists, every section cites Go file:line, reviewed for completeness against client_connect.go, server_handler.go, share/tunnel/*.go, share/settings/*.go.",
 deps=[], labels=["phase-0","docs","protocol"], p=0, parent="E0")
bead("S1", "Spike: Rust client (russh + tokio-tungstenite) talks to stock Go chisel server",
 "Throwaway crate under spikes/rust-client. Test-first: an integration test that builds/starts the Go chisel server (`go build .` at repo root) with --auth, starts an echo TCP server, then the Rust spike connects over ws://, authenticates, sends `config` with one remote, opens a `chisel` channel, round-trips bytes. Record findings (kex/cipher/hostkey compatibility, global-request reply handling, channel extra data, any russh gaps) in docs/decisions/0001-ssh-library.md with a keep/replace verdict for russh. " + TDD,
 "Integration test green in CI; decision record committed with verdict.",
 deps=[], labels=["phase-0","spike","rust"], p=0, parent="E0")
bead("S2", "Spike: russh server accepts stock Go chisel client",
 "Throwaway crate under spikes/rust-server. Test-first: integration test starting the Rust spike server (WS upgrade with subprotocol chisel-v3 -> russh server, password auth, handle `config`, accept `chisel` channel and dial destination) and the stock Go chisel client forwarding a local port to an echo server; bytes round-trip. Append findings to docs/decisions/0001-ssh-library.md. " + TDD,
 "Integration test green in CI; decision record updated.",
 deps=[], labels=["phase-0","spike","rust"], p=0, parent="E0")

# ---------------- Phase 1: harness ----------------
bead("H1", "Conformance harness skeleton (Go module conformance/)",
 "New Go module at conformance/. Package harness: resolve CHISEL_SERVER_BIN / CHISEL_CLIENT_BIN (default: build the Go chisel from repo root), free-port allocation, spawn processes with args/env, readiness detection (poll the listening port / log line, with timeout), log capture attached to test output on failure, guaranteed teardown, helpers: TCP echo server, HTTP test server, `assertRoundTrip`. Tests must only use binaries + network (no importing chisel packages). Test IDs: every test name carries a tag comment `// conformance:tags mvp|viable|parity` parsed by tooling. " + TDD,
 "`cd conformance && go test ./...` green against the Go binary; one smoke test (local TCP forward) proves the harness; README in conformance/ documents env vars and tags.",
 deps=[], labels=["phase-1","harness"], p=0, parent="E1")
bead("H2", "Matrix runner across {go,rust} x {client,server}",
 "Script (conformance/run-matrix.sh or a Go cmd) that builds both implementations (Rust: `cargo build --release` in rust/, skipping gracefully if the Rust binary doesn't exist yet) and runs the suite for the 4 combos, emitting per-combo JSON results (go test -json) under conformance/results/. Make target `make conformance`. " + TDD,
 "Running the matrix produces 4 result files; go x go is fully green; missing rust binary yields all-fail for those combos rather than a crash.",
 deps=["H1"], labels=["phase-1","harness"], p=0, parent="E1")
bead("H3", "Ratchet: expectation files + CI gate",
 "conformance/expectations/<combo>.txt lists tests expected to pass. A checker fails if (a) an expected test fails (regression) or (b) an unexpected test passes (must be added to the list in the same PR). go-go expectations = all tests. Wire into GitHub Actions on every push/PR. " + TDD,
 "CI job `conformance` enforces ratchet; checker has its own unit tests covering regression and unexpected-pass cases.",
 deps=["H2"], labels=["phase-1","harness","ci"], p=0, parent="E1")
bead("H4", "Coverage-guided gap report for the Go binary",
 "Build the Go chisel with `go build -cover`, run the conformance suite with GOCOVERDIR set, produce `go tool covdata` per-package and per-function report (conformance/coverage/). Script + CI artifact. Gaps found become new beads (type task, label phase-1,gap, discovered-from this bead).",
 "Report generated in CI; gap beads filed for every uncovered user-facing code path (main.go, client/, server/, share/tunnel, share/settings).",
 deps=["H1"], labels=["phase-1","harness","coverage"], p=1, parent="E1")
bead("H5", "Behaviour catalogue docs/behaviour.md",
 "Enumerate every CLI flag, env var (CHISEL_KEY, AUTH, PORT, HOST, etc.), default, help/version output, and observable behaviour of server and client from main.go and config structs. Each item gets an ID (B-xxx) and the conformance test(s) that cover it, or `UNCOVERED`.",
 "docs/behaviour.md complete; every item mapped to tests or marked UNCOVERED; UNCOVERED items listed in bead H-gaps follow-ups.",
 deps=["R1"], labels=["phase-1","docs"], p=1, parent="E1")
for key, title, srcs, tag in [
 ("C1","Port e2e: basic TCP forwarding, multiple remotes, proxy, stdio","test/e2e/base_test.go, proxy_test.go, setup_test.go","mvp"),
 ("C2","Port e2e: auth, preconfig, env key, fingerprint","test/e2e/auth_test.go, preconfig_test.go, env_key_test.go","mvp"),
 ("C3","Port e2e: TLS (server cert, client CA, mTLS, skip-verify)","test/e2e/tls_test.go, cert_utils_test.go","viable"),
 ("C4","Port e2e: SOCKS5 (forward and reverse)","test/e2e/socks_test.go","viable"),
 ("C5","Write e2e: reverse tunnels (R:) and server --reverse gating","(new) reverse remotes incl. R:socks, reverse disabled rejection","viable"),
 ("C6","Port e2e: keepalive, half-close, ws limits, reconnect/backoff","test/e2e/keepalive_test.go, halfclose_test.go, ws_limit_test.go, client/client_retry_test.go (behaviour only)","viable"),
 ("C7","Port e2e: UDP and SOCKS UDP (interop, limits, transfer, stress)","test/e2e/udp_test.go, socks_udp*_test.go","parity"),
 ("C8","Port e2e: ACLs (channel, socks, reload) and authfile reload","test/e2e/acl_channel_test.go, acl_socks_test.go, acl_reload_test.go, share/settings/users_watch_test.go (behaviour)","parity"),
]:
    bead(key, title,
     f"Port {srcs} to the binary-driven harness in conformance/ (no in-process chisel imports). Preserve every assertion of the originals; add missing edge cases you notice. Tag tests `{tag}`. Add tests to the go-go expectations file. Tests must pass against the Go binary - if one fails against Go, the test is wrong, not chisel (or file a bug bead).",
     f"All ported tests green for go x go in CI; original test cases accounted for (list in PR/commit body); tests tagged `{tag}`.",
     deps=["H1"], labels=["phase-1","harness","e2e",f"tag-{tag}"], p=0 if tag=="mvp" else 1, parent="E1")
bead("C9", "Write e2e for catalogue gaps: CLI flags, env vars, help/version",
 "Using docs/behaviour.md UNCOVERED items and the H4 coverage report: --pid, --host/--port/PORT, --backend, --header, --hostname, --sni, --proxy (http and socks), --max-retry-count/--max-retry-interval, --keygen/--keyfile, -v, help text, --version, exit codes and error messages for bad remotes. Tag appropriately.",
 "Every catalogue item mapped to a test; go x go green.",
 deps=["H5","H4"], labels=["phase-1","harness","e2e"], p=1, parent="E1")
bead("X1", "Fixtures: deterministic key derivation vectors",
 "Small Go program (conformance/fixtures/gen) emitting JSON vectors: for a set of seeds (incl. empty, unicode, long) the PEM private key, public key, and fingerprint produced by share/ccrypto (Seed2PEM / determ_rand / generate_key_go119), plus `--keygen` output and CHISEL_KEY handling. Commit generated fixtures/keys.json and a Go test that regenerates and diffs.",
 "fixtures/keys.json committed; regeneration test green.",
 deps=[], labels=["phase-1","fixtures","crypto"], p=0, parent="E1")
bead("X2", "Fixtures: UDP framing golden bytes",
 "Per docs/protocol.md, capture exact on-the-wire bytes of UDP packet framing (gob or otherwise) for representative packets (src addr variants, empty/large payloads) as fixtures/udp_frames.json with a Go regeneration test.",
 "Fixtures committed; regeneration test green.",
 deps=["R1"], labels=["phase-1","fixtures","protocol"], p=1, parent="E1")
bead("X3", "Fixtures: remote-string and users/authfile parse tables",
 "Export the table cases from share/settings/remote_test.go and users tests (plus extra edge cases) as fixtures/remotes.json and fixtures/users.json: input -> parsed fields or error. Go test asserts the Go implementation matches the fixtures.",
 "Fixtures committed; Go test green.",
 deps=[], labels=["phase-1","fixtures"], p=0, parent="E1")

# ---------------- Phase 2: Rust MVP ----------------
bead("M1", "Rust workspace skeleton + CLI shell",
 "rust/ cargo workspace: crates chisel-core (settings, parsing, crypto), chisel-tunnel (shared ssh/ws plumbing), chisel-client, chisel-server, chisel (bin). clap CLI with `server` and `client` subcommands matching Go flag names (unimplemented flags error clearly), --help, --version. CI: fmt, clippy -D warnings, test. Update H2 runner to point at the binary. Apply decision from docs/decisions/0001. " + TDD,
 "cargo test/clippy/fmt green in CI; binary builds; `chisel --version` test.",
 deps=["S1","S2"], labels=["phase-2","rust"], p=0, parent="E2")
bead("M2", "Rust: remote string parsing (TDD from fixtures/remotes.json)",
 "Implement remote parsing in chisel-core driven by a test that iterates fixtures/remotes.json. " + TDD,
 "All fixture cases pass; property/edge tests added.",
 deps=["M1","X3"], labels=["phase-2","rust"], p=0, parent="E2")
bead("M3", "Rust: users/auth parsing and matching (TDD from fixtures/users.json)",
 "Implement --auth parsing, authfile JSON parsing, address regex matching in chisel-core driven by fixtures/users.json. " + TDD,
 "All fixture cases pass.",
 deps=["M1","X3"], labels=["phase-2","rust"], p=0, parent="E2")
bead("M4", "Rust: key derivation bit-compatible with Go (TDD from fixtures/keys.json)",
 "Reproduce Go's deterministic seed->ECDSA key exactly, --keygen, --keyfile, CHISEL_KEY, fingerprint formatting. Driven by fixtures/keys.json. " + TDD,
 "Every vector matches byte-for-byte.",
 deps=["M1","X1"], labels=["phase-2","rust","crypto"], p=0, parent="E2")
bead("M5", "Rust client: WS+SSH connect, config, local TCP forward",
 "Implement client: connect ws://, SSH handshake, fingerprint check, send `config`, local TCP listeners opening `chisel` channels. Red = enable C1 mvp tests for rust-client x go-server combo in expectations one at a time. " + TDD,
 "C1 mvp tests green for rust-client x go-server, added to expectations.",
 deps=["M2","H3","C1"], labels=["phase-2","rust","client"], p=0, parent="E2")
bead("M6", "Rust server: WS upgrade, SSH server, config handling, channel dial",
 "Implement server: HTTP listener, WS upgrade with chisel-v3, SSH server with host key from M4, auth via M3, `config` validation + version check, `chisel` channel -> dial destination. Red = C1 mvp tests for go-client x rust-server and rust x rust. " + TDD,
 "C1 mvp tests green for go-client x rust-server and rust x rust.",
 deps=["M2","M3","M4","H3","C1"], labels=["phase-2","rust","server"], p=0, parent="E2")
bead("M7", "Rust: auth + fingerprint conformance in all combos",
 "Make C2 tests pass in the 3 non-go combos (wrong password, unknown user, fingerprint mismatch, env key, preconfig). " + TDD,
 "C2 green in all 4 combos.",
 deps=["M5","M6","C2"], labels=["phase-2","rust"], p=0, parent="E2")
bead("M8", "Rust: graceful shutdown, signals, logging (-v) parity",
 "SIGINT/SIGTERM handling, clean channel teardown, log format/levels close to Go where tests observe them. " + TDD,
 "Relevant conformance tests green; unit tests for shutdown paths.",
 deps=["M5","M6"], labels=["phase-2","rust"], p=1, parent="E2")

# ---------------- Phase 3: Viable ----------------
for key, title, deps, desc in [
 ("V1","Rust: TLS server and client",["M7","C3"],"rustls: --tls-key/--tls-cert/--tls-ca on server, https/wss + --tls-ca/--tls-skip-verify/--tls-cert/--tls-key on client. Make C3 green in all combos."),
 ("V2","Rust: reverse tunnels (R:) and --reverse",["M7","C5"],"Server-side listeners for reverse remotes, channel open from server to client, --reverse gating. Make C5 green in all combos."),
 ("V3","Rust: SOCKS5 (TCP) forward and reverse",["M7","C4"],"Server --socks5, `socks` remote, R:socks. Make C4 green in all combos."),
 ("V4","Rust: stdio remotes",["M7","C1"],"stdio:host:port remotes. Make stdio tests in C1 green in all combos."),
 ("V5","Rust: keepalive, reconnect backoff, half-close, ws limits",["M7","C6"],"--keepalive ping loop with timeout, --max-retry-count/--max-retry-interval backoff, TCP half-close propagation. Make C6 green in all combos."),
 ("V6","Rust client: --proxy (http CONNECT/socks), --header, --hostname, --sni",["M7","C9"],"Make related C9 tests green in all combos."),
 ("V7","Rust server: --backend, --host/--port/PORT, --pid, --keepalive",["M7","C9"],"Non-WS requests reverse-proxied to --backend; env defaults. Make related C9 tests green."),
 ("V8","Rust server: --authfile with live reload",["M7","C8"],"File watch (notify) + reload semantics matching Go. Make authfile-reload tests in C8 green."),
]:
    bead(key, title, desc + " " + TDD, "Target tests green in all 4 combos and added to expectations.", deps=deps, labels=["phase-3","rust"], p=2, parent="E3")
bead("V9", "Release v0.1: viable Rust chisel",
 "README for the Rust port, GitHub Actions release workflow building linux/macOS binaries on tag, changelog.",
 "Tagged release with binaries; viable-tagged tests green in all combos.",
 deps=["V1","V2","V3","V4","V5","V6","V7","V8"], labels=["phase-3","release"], p=2, parent="E3")

# ---------------- Phase 4: Parity ----------------
for key, title, deps, desc in [
 ("P1","Rust: UDP forwarding (fixture-driven framing)",["M7","X2","C7"],"Implement UDP framing from fixtures/udp_frames.json first (unit, red/green), then UDP remotes. Make C7 udp tests green in all combos."),
 ("P2","Rust: SOCKS UDP ASSOCIATE incl. limits and stress",["P1","V3","C7"],"Make C7 socks_udp tests green in all combos."),
 ("P3","Rust: ACLs (channel, socks, reload)",["V3","V8","C8"],"Make C8 ACL tests green in all combos."),
 ("P4","Rust server: Let's Encrypt (--tls-domain)",["V1"],"Autocert via rustls-acme or similar; test against a local ACME (pebble) in conformance where feasible."),
]:
    bead(key, title, desc + " " + TDD, "Target tests green in all 4 combos.", deps=deps, labels=["phase-4","rust"], p=2, parent="E4")
bead("P5", "Parity sweep: every conformance test green in all 4 combos",
 "Close remaining gaps until expectation files for all combos equal the full suite. File a bead per discovered gap.",
 "All 4 expectation files == full suite; behaviour catalogue fully covered.",
 deps=["P1","P2","P3","P4","V9","C9"], labels=["phase-4"], p=2, parent="E4")

# ---------------- Phase 5 ----------------
bead("Z1","Benchmark Rust vs Go (port test/bench)","Port test/bench to drive both binaries; record throughput/latency/memory in docs/perf.md; file beads for regressions >10%.","docs/perf.md with comparison.", deps=["P5"], labels=["phase-5","perf"], p=3, parent="E5")
bead("Z2","Fuzzing: remote parse, config JSON, UDP frames","cargo-fuzz targets with seed corpora from fixtures; CI smoke run.","Fuzz targets committed; no crashes in 10 min each.", deps=["M2","P1"], labels=["phase-5","security"], p=3, parent="E5")
bead("Z3","Cross-platform release matrix incl. Windows","Extend release workflow: linux (gnu/musl, amd64/arm64), macOS, Windows; run conformance on each OS in CI.","Release artifacts for all targets; CI green on all OSes.", deps=["V9"], labels=["phase-5","release"], p=3, parent="E5")
bead("Z4","Upstream sync procedure","Document and script rebasing the fork on jpillora/chisel master, rerunning matrix, filing beads for new upstream behaviour.","docs/upstream-sync.md + script; one sync performed.", deps=["H3"], labels=["phase-5","process"], p=3, parent="E5")

# ---------------- create ----------------
ids = {}
def run(*a):
    r = subprocess.run(["bd", *a], capture_output=True, text=True)
    if r.returncode: sys.exit(f"bd {' '.join(a)} failed: {r.stderr}")
    return r.stdout.strip()
for b in B:  # epics first (they come first in list)
    args = ["create", b["title"], "-t", b["t"], "-p", str(b["p"]), "-d", b["desc"], "--acceptance", b["acc"], "--silent"]
    if b["labels"]: args += ["-l", ",".join(b["labels"] + [f"key-{b['key']}"])]
    if b["parent"]: args += ["--parent", ids[b["parent"]]]
    ids[b["key"]] = run(*args)
for b in B:
    for d in b["deps"]:
        run("dep", "add", ids[b["key"]], ids[d])
json.dump(ids, open("seed-ids.json", "w"), indent=1)
print(json.dumps(ids))
