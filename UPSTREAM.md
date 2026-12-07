# Syncing with jpillora/chisel

The Go original lives in-tree at `upstream/chisel/` (Go module `github.com/jpillora/chisel`). It is
the reference implementation the conformance suite compares the Rust port against, so it follows
upstream and we change it as little as possible. The repository's history contains upstream's, so
a subtree-style merge finds a common ancestor and brings in only what changed.

## Pulling a new upstream release

The procedure and the post-sync checklist are in [docs/upstream-sync.md](docs/upstream-sync.md).
In short, on a fresh bead branch:

```bash
scripts/upstream-sync --check            # is there a newer release?
scripts/upstream-sync --dry-run v1.13.1  # what would change, or conflict
scripts/upstream-sync v1.13.1            # the merge commit, and UPSTREAM.md's "Current upstream"
```

The script fetches the tag from https://github.com/jpillora/chisel into `refs/upstream/tags/`
and does `git merge -X subtree=upstream/chisel` of it. It stops on conflicts (keep every item of
the lists in "Our changes inside upstream's tree" intact). It lands with a merge commit like every
other PR; never squash or rebase it, which would lose the shared history the next sync depends on.

`-X subtree=upstream/chisel` makes git match upstream's root-level files (`main.go`, `share/`,
`client/`, ...) to `upstream/chisel/`. Upstream's own `.github/` files merge to
`upstream/chisel/.github/` too: its `goreleaser.yml`, `ko-base.Dockerfile` and `releases/` live
there (they are unused: our own release pipeline is `.github/workflows/release.yml`), and its
`.github/workflows/*` arrive as inert files under `upstream/chisel/.github/workflows/`, except the
ones listed under "Upstream files not kept here"; our real workflows are in `.github/workflows/` at
the root and are never touched by a sync.

Upstream's `README.md` is the source of the user documentation in our root `README.md` (below its
first rule). It is not kept under `upstream/chisel/`, so an upstream edit to it shows up as a
modify/delete conflict; copy any wanted change to the root by hand. Its `LICENSE` is kept at
`upstream/chisel/LICENSE` (the root `LICENSE` also names us).

## Our changes inside upstream's tree

Current upstream: `v1.13.0` (`5ee6c74d60d96a75afb18bc866eb19327170aeed`)

That is the jpillora/chisel commit `upstream/chisel/` was last synced to. The lists below are
**every** difference between it and `upstream/chisel/`. `scripts/test_upstream_tree.py` diffs the
two trees and fails if a change is missing from the lists, or if a listed entry no longer differs.
None of them changes production Go code.

### New files

Upstream has no file at these paths. Merges stay clean because upstream never touches them.

- `share/ccrypto/fixtures_test.go`: regenerates `fixtures/keys.json` and runs its key CLI cases.
- `share/ccrypto/fixtures_formats_test.go`: key-file format cases.
- `share/ccrypto/fixtures_portability_test.go`: pins the LF `.gitattributes` entries and the Windows exe suffix.
- `share/ccrypto/testdata/*.pem`: key files for those tests.
- `share/settings/fixtures_test.go`: asserts `share/settings` against `fixtures/remotes.json`, `users.json` and `config.json`.
- `share/tunnel/udp_fixtures_test.go`: UDP framing golden bytes (`fixtures/udp.json`).
- `share/tunnel/socks_port_test.go`: reserves a port free for both TCP and UDP for the udpsocks unit tests (pf-qh3k).
- `client/free_port_test.go`: `freeTestPort`, a free port for `TestCustomHeaders`' remote (pf-81n).

### Edited upstream files

These can conflict on a sync. Re-apply the change on conflict.

- `test/e2e/setup_test.go`, `test/e2e/socks_udp_test.go`: a race-free SOCKS UDP disconnect test (pf-pln).
- `share/settings/users_watch_test.go`: `TestWatchRenameOver` renames through `renameOver`, which retries on
  Windows while the watcher's reload still holds the target open ("Access is denied", crs-p4j3).
- `share/tunnel/socks_test.go`: `newSocksTestProxy` takes its port from `socksTestPort` (pf-qh3k).
- `client/client_test.go`: `TestCustomHeaders` takes its remote's port from `freeTestPort` instead of 9000,
  waits for the header with a timeout rather than an unbounded `WaitGroup`, and
  `TestCustomHeadersWithPort9000Held` runs it with port 9000 taken (pf-81n).
- `test/bench/perf.md`: a link to our benchmark workflow and results (crs-cl3.1).
- `go.mod`, `go.sum`: `golang.org/x/net` 0.63.0, `x/crypto` 0.59.0, `x/sync` 0.25.0, `x/sys` 0.50.0,
  `x/text` 0.44.0 and `go 1.26.0`, from a Dependabot bump (0c90dcb, reviewed in pf-u21) merged
  before the no-bump rule below. On a sync, take upstream's `go.mod` unless it is older than these,
  then `go mod tidy`. Never bump it otherwise (crs-bme stopped Dependabot doing it).

### Upstream files not kept here

When the Go tree moved under `upstream/chisel/` (07f4a6c), these upstream root files went to the
repository root, which now has its own version of each. If a sync changes one upstream, git
reports a modify/delete conflict: keep it deleted (`git rm`), and port any change we want to the
root file by hand.

- `README.md`: the root `README.md` carries upstream's user documentation below its first rule.
- `Makefile`, `.gitignore`, `.codespellrc`: the root's, which also cover the Rust workspace.
- `.github/dependabot.yml`, `.github/workflows/ci.yml`, `.github/workflows/promote.yml`: our own
  workflows live in the root `.github/`. Upstream's other `.github/` files (goreleaser, ko,
  release notes) are kept, inert, under `upstream/chisel/.github/`.

`LICENSE` is upstream's own file, unchanged; the root `LICENSE` also names us.

The three fixtures tests read `../../../../fixtures/` and `../../../../.gitattributes` (the repository
root, four levels up from `upstream/chisel/share/<pkg>`); if the layout ever changes, so do those paths.
`.gitattributes` at the root pins `upstream/chisel/share/ccrypto/testdata/**` to LF.

When you add or remove a change inside `upstream/chisel/`, update these lists in the same PR.

## Known vulnerability findings in upstream's dependencies

`upstream/chisel/go.mod` only moves with an upstream merge, so we don't bump its dependencies to
silence govulncheck. Instead they're listed here until upstream fixes them or a sync takes them in
(bead crs-9ax). Our own `conformance/` module is gated in CI by `scripts/govulncheck-conformance`.
The `Govulncheck` workflow (pull requests that touch Go, and weekly) also scans upstream with
`scripts/govulncheck-upstream`: report-only, in the job summary, so a new finding shows up here
without failing anyone's change.

As of govulncheck v1.10.0 (binary mode on `upstream/chisel` built with its `toolchain go1.27.0`),
the findings its code reaches are:

- `github.com/gorilla/websocket` v1.5.3, GO-2026-6278: the client's WebSocket mask key comes from
  a weak PRNG. The fix is only in v1.5.4-0.20240701034025-d67f41855da4 and later (no tagged release).
  Conformance is unaffected: masking only hides bytes from intermediaries, and frames still unmask
  correctly at the other end.
- Standard library: GO-2026-6603, 6605, 6607, 6608, 6610, 6611, 6612, 6613, 6617, 6809 and 6859,
  all fixed in go1.27.4. CI builds the Go binary with the latest stable Go (`check-latest: true`),
  so CI-built binaries already have them. A local build uses go1.27.0 unless a newer Go is installed.
