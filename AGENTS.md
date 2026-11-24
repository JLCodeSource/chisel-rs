# chisel-rs

Agent instructions for this repo: the single source of truth for every agent (Claude Code, Codex, Cursor, …). `CLAUDE.md` only imports this file.

A Rust port of [jpillora/chisel](https://github.com/jpillora/chisel), wire-compatible with the Go original.

## Layout
- `/` (root): upstream Go chisel. The **reference implementation**. Do not change its behaviour; only add test seams if a bead says so.
- `conformance/`: Go module, a black-box e2e suite that drives binaries via `CHISEL_SERVER_BIN` / `CHISEL_CLIENT_BIN`. It never imports chisel packages.
- `conformance/expectations/<combo>.txt`: the ratchet, listing the tests expected to pass per combo (`go-go`, `rust-go`, `go-rust`, `rust-rust`, written client-server).
- `fixtures/`: language-neutral golden data generated from Go (keys, remotes, users, UDP frames).
- `rust/`: the cargo workspace.
- `docs/`: protocol.md, behaviour.md, decisions/, orchestration.md.

## Non-negotiable: red, green, refactor
Every change to behaviour goes through all three steps, as **separate commits**:
1. **Red**: `test: <what>`. Add a failing test (unit, fixture-driven, or by adding a conformance test to an expectations file). Run it and **show it failing** for the right reason. Paste the failure summary into the commit body.
2. **Green**: `feat: <what>` / `fix: <what>`. Make the smallest change that passes. The whole suite must be green.
3. **Refactor**: `refactor: <what>`. Clean up with the tests still green. **Never skip this step.** If the code you just touched needs nothing, look more widely (neighbouring modules, the harness, shared helpers, duplicated test setup) and make a broader refactor in its own `refactor:` commit.

Rules:
- No production code without a failing test that demands it. No "I'll add tests after".
- Never weaken, skip or delete a test to get to green. If a test is wrong, fix it in its own `test:` commit, with the reason.
- Never remove a line from an expectations file unless the bead explicitly allows it. Regressions are bugs: file a bead.
- Conformance tests must pass against the Go binary (`go-go`). If one fails against Go, the test is wrong.
- Before every push: `cargo fmt --check && cargo clippy -- -D warnings && cargo test` in `rust/`, `go test ./...` in `conformance/` (and at the root if Go was touched), and the matrix ratchet once it exists.
- Also before every push: `python3 -m unittest discover -s scripts -p 'test_*.py'`, and `python3 scripts/commit-lint origin/main HEAD` (CI runs the same over each push: bad subjects fail, red/green-order findings are warnings).

## Branches and pull requests
Every bead lands through its own branch and pull request. **Nobody pushes straight to `main`.**
- **Workers:** do the work on `bead/<id>` (for example `bead/crs-05d.7`), push that branch, and open a PR against `main`. Use the REST API: `gh api repos/JLCodeSource/chisel-rs/pulls -f title='<bead-id>: <title>' -f head='bead/<id>' -f base=main -f body='<report>'`.
  - The PR title starts with the bead id. The body carries the worker's report: the red/green/refactor commit list, checks run and their results, tests added, follow-on beads and open questions.
  - Keep the branch up to date by rebasing on `origin/main`, and force-push with lease. Don't merge `main` into it.
  - Workers never merge their own PR.
- **The orchestrator integrates PRs one at a time,** acting as an expert coder and code reviewer. For each PR:
  1. Review the diff as a senior reviewer would: correctness, Go parity, the red → green → refactor history, test quality, any weakened or deleted assertions, naming and structure.
  2. Assess fit with the rest of the codebase. Decide whether integrating it calls for a wider refactoring. A small one is done on the branch, or as a follow-up commit before merge; a larger one becomes a bead.
  3. Check out the branch, rebase it on the latest `main`, and run the **full** checks: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` in `rust/`; `go test ./...` in `conformance/` (and at the root if Go was touched); `make ratchet` twice; the `scripts/` unittests; `scripts/commit-lint`.
  4. If it's not ready, comment on the PR with specific feedback and send the worker back. If it is, merge it with a fast-forward or rebase merge so the red/green/refactor commits stay visible, then delete the branch.
  5. Close the bead only once its PR has merged, then `bd sync`.
- **Close merged branches on the remote.** A merged branch is deleted straight away (`git push origin --delete <branch>`, or the PR merge's delete-branch option). Never delete a branch whose commits aren't on `main`. The orchestrator checks for leftover merged branches on every tick.

## Beads (issue tracking)
Beads (`bd`) is the source of truth for work. **The beads data lives outside the repo's working tree:** in the beads Dolt database, synced through the Dolt remote (`bd dolt remote list`). It isn't stored as files in the source tree, and commits don't carry bead changes.
- Setup in a fresh clone: `npm i -g @beads/bd && bd bootstrap && git config beads.role maintainer`. `bd bootstrap` pulls the database from the Dolt remote.
- `bd show <id>` shows a bead, with its acceptance criteria and dependencies. `bd ready` lists the beads that are ready to work on.
- Workers update their own bead as they go: notes, and status when blocked. They file discovered work with `bd create ... --deps discovered-from:<your-id>`. Don't widen your own scope.
- **Every session syncs its beads with `bd sync` as its last action before reporting ready for archival.** `bd sync` pulls, merges (it resolves concurrent edits itself and halts on real conflicts, which must then be resolved, never overwritten), and pushes. A session is not ready for archival until `bd sync` has succeeded.
- Status flow:
  - The orchestrator sets `in_progress` when it dispatches a bead.
  - The worker adds a note that its PR is open, with the PR number.
  - The orchestrator closes the bead once the PR has merged.
- **Stop-gap until the Dolt remote works.** On 2026-11-24 the first `bd dolt push` to the GitHub Dolt remote (`refs/dolt/data`) was refused with HTTP 403 from cloud sessions (bead crs-312). Until that's fixed, `.beads/issues.jsonl` and `scripts/beads-sync` stand in for the remote, and the orchestrator alone commits them. Once `bd sync` works, the JSONL file and the inbox mechanism are removed from the repo, and this paragraph is deleted.

## Session wrap-up (every session, workers and orchestrator)
Before a session reports that its work is finished:
1. Close off everything necessary. Workers: all work is committed on `bead/<id>`, rebased on `origin/main`, pushed, with the PR open and the full checks green. Leave no loose ends.
2. Raise follow-on beads for anything that would improve the system or the platform, including wider refactorings that warrant a bigger change.
3. **Push the beads with `bd sync`. This is the last action before reporting.**
4. Report up the chain: worker → orchestrator (and in the PR body), orchestrator → user. Cover everything done, what was verified and how, the PR link, the follow-ons raised, and an explicit `READY FOR ARCHIVAL`.
5. **No session is archived without the user's approval.** Workers don't archive themselves; the orchestrator asks the user before archiving any worker.

See `docs/orchestration.md` for how sessions are dispatched.
