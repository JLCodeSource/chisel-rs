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

## Branches
- Work on a local branch `bead/<id>` and land it by rebasing and pushing to `main`.
- **Close merged branches on the remote.** If you pushed any branch to `origin`, delete it as soon as its commits are on `main` (`git push origin --delete <branch>`), and confirm with `git ls-remote --heads origin` that only `main` and unmerged branches remain. Never delete a branch whose commits aren't on `main`.
- The orchestrator checks for merged remote branches on every tick and deletes any that are left.

## Beads (issue tracking)
Beads (`bd`) is the source of truth for work. `.beads/issues.jsonl` is committed; the Dolt DB is not.
**Only the orchestrator writes `.beads/issues.jsonl`.** Workers never commit changes to it; concurrent edits to that file lost beads in rebases.
- Setup in a fresh clone: `npm i -g @beads/bd && bd bootstrap && git config beads.role maintainer`
- `bd show <id>`: read your bead, including acceptance criteria and dependencies.
- Discovered work (workers): `bd create ... --deps discovered-from:<your-id>`, then `bd show <new-id> --json | jq -c '.[]' >> .beads/inbox/<your-id>.jsonl` and commit that file (`chore(beads): inbox from <your-id>`). Unique filenames never conflict. Don't widen your own scope.
- Done (workers): don't close the bead yourself. Your final report and pushed commits are the signal; the orchestrator verifies, then closes it.
- Orchestrator: `bd import` each inbox file, delete it, then `bd export -o .beads/issues.jsonl` and commit.
- If you ever must resolve a conflict in `.beads/issues.jsonl`, never take one side: merge line by line (one issue per line; for the same id keep the newer `updated_at`), and check that no id disappeared.

## Session wrap-up (every session, workers and orchestrator)
Before a session reports that its work is finished:
1. Close off everything necessary: commit and push all work, leave no loose ends.
2. Raise follow-on beads for anything that would improve the system or the platform, including wider refactorings that warrant a bigger change.
3. Push the bead status (workers: their inbox file; orchestrator: `.beads/issues.jsonl`).
4. Report up the chain (worker → orchestrator, orchestrator → user): everything done, what was verified and how, follow-ons raised, and an explicit readiness for archival.
5. **No session is archived without the user's approval.** Workers don't archive themselves; the orchestrator asks the user before archiving any worker.

See `docs/orchestration.md` for how sessions are dispatched.
- If `git status` doesn't show `.beads/` files, check `.git/info/exclude`. `bd` sometimes adds `.beads/` there; delete that line.
