# Syncing upstream/chisel with a jpillora/chisel release

`upstream/chisel/` is the Go reference implementation: the conformance suite's `go-go` combo
*is* upstream, and every Rust combo is measured against it. A sync is how a new upstream
behaviour reaches us. This is the procedure (bead crs-cl3.4). [UPSTREAM.md](../UPSTREAM.md) has
the background: the subtree layout, and the lists of our changes inside `upstream/chisel/`.

**Never merge an upstream update straight to `dev` or `main`.** A sync is a bead with its own branch and
PR, like any other change, and it lands with a merge commit (never squash or rebase it: the next
sync needs the shared history).

## 1. Is there a new release?

```sh
scripts/upstream-sync --check
```

This prints `up to date: vX` (exit 0), or `new upstream release: vY (current vX)` (exit 3). The
Upstream watch workflow (job `watch` of `.github/workflows/nightly.yml`) runs it weekly and opens one issue
per new release. It only reads the repository and writes issues: it never opens a PR and never
merges.

## 2. Dry run

```sh
scripts/upstream-sync --dry-run vY
```

This does the merge in a throwaway worktree and reports either the files that would change or the
conflicts, with advice for each. It changes nothing, and can run on any branch. Read upstream's
release notes and `git log --oneline vX..vY` (the tags are fetched to `refs/upstream/tags/`) at
the same time.

## 3. The merge

On a fresh bead branch (`git switch -c bead/<id> origin/dev`):

```sh
scripts/upstream-sync vY
```

It refuses `main`, `dev` and a dirty tree. It makes the subtree merge commit
`Merge upstream jpillora/chisel vY` and moves UPSTREAM.md's `Current upstream` line to `vY`.
If git stops on conflicts, the script lists each file with what to do:

- **Both changed** (one of our "Edited upstream files"): keep upstream's change and re-apply ours
  on top. `go.mod` and `go.sum`: take upstream's versions unless they are older than ours, then
  `go mod tidy`.
- **Deleted here** (a file in "Upstream files not kept here", such as `README.md` or `Makefile`):
  keep it deleted (`git rm <path>`), and port any change we want to the root file by hand.

Then `git commit` to finish the merge.

## 4. Post-sync checklist

Work through it on the same branch, and record what you did in the PR body.

1. **Our changes are still exactly the listed ones.**
   `python3 -m unittest scripts/test_upstream_tree.py` diffs `upstream/chisel/` against the new
   upstream commit. Update UPSTREAM.md's lists if a change was dropped (upstream adopted it) or a
   conflict forced a new one.
2. **Go still builds and its tests pass:**
   `cd upstream/chisel && go build ./... && go test ./...`. This includes our fixtures tests, which
   pin `fixtures/` to the new Go. If a fixture changes, Go is the reference: update the fixture,
   and the Rust side gets a bead.
3. **The reference combo is green:** `make ratchet` twice. `go-go` must pass every line of
   `conformance/expectations/go-go.txt`. A go-go failure means upstream changed behaviour that a
   conformance test pins: fix or replace the test so that it passes against Go (AGENTS.md: if it
   fails against Go, the test is wrong).
4. **Diff the behaviour.** For each user-visible change in the release notes and in the
   `git log vX..vY` of `upstream/chisel/`:
   - add or update its row in [behaviour.md](behaviour.md) (`scripts/behaviour-check --check`
     keeps the rows and the tests in step);
   - add a conformance test that passes against Go;
   - run the matrix. Where a Rust combo fails, **do not** add it to the Rust expectations: file a
     bead per gap (`bd create … --deps discovered-from:<sync bead>`), and the Rust port catches up
     red-green-refactor as usual.
5. **Re-run govulncheck.** `scripts/govulncheck-conformance` for our module, and
   `scripts/govulncheck-upstream` for upstream (a binary scan; it reports and never fails, and the
   weekly `Govulncheck` workflow runs both).
   Update "Known vulnerability findings" in UPSTREAM.md, and close the parts of crs-9ax that the
   release fixed.
6. **Docs.** Port wanted changes from upstream's `README.md` into the root `README.md` (below its
   first rule), and from the other files not kept here into their root equivalents. Check
   `--help` changes against the golden help screens (`crates/cli/tests`), since every help line is
   a parity test.
7. **The usual checks** (AGENTS.md), then the PR: title `<bead id>: sync upstream/chisel to vY`,
   with the release notes summarised, the checklist results, and the beads filed for Rust gaps.
