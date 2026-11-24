# Orchestration

One long-running **orchestrator** session (Opus) dispatches beads to **worker** sessions (Sonnet), one bead per worker. It then integrates their pull requests one at a time, as expert coder and code reviewer.

## Orchestrator tick (about every 30 min, via send_later)
1. **Usage guard.**
   - Read the latest rate-limit info.
   - If any window is rejected, or overage is in use, do nothing and schedule the next tick just after the reset. Never run on credit.
   - Respect the user's weekly cap, and pause dispatch above about 80% of the 5-hour window. The user runs other sessions on the same allowance.
2. **Sync.** Run `bd sync` (see the stop-gap note in AGENTS.md while the Dolt remote is blocked), and `git fetch origin`.
3. **Integrate open PRs, one at a time, oldest first.** For each PR from a worker that reports READY FOR ARCHIVAL:
   - **Review** the diff as a senior reviewer:
     - correctness and parity with the Go reference;
     - the red (`test:` with failure output) → green → refactor history, with refactor mandatory;
     - any weakened, skipped or deleted assertions, and any removed expectation lines;
     - test quality, naming and structure.
   - **Assess integration.** Does it fit the surrounding code? Does it duplicate something? Does landing it call for a wider refactoring? Do small refactors as a commit on the branch before merging. Larger ones become a bead.
   - **Test before merging.** Check out the branch, rebase it on the latest `main`, and run the full checks:
     - in `rust/`: fmt, clippy `--all-targets -D warnings`, and test;
     - in `conformance/`: `go test ./...` in a clean env;
     - the root Go tests, if touched;
     - `make ratchet` twice;
     - the `scripts/` unittests;
     - commit-lint.
   - **Decide.**
     - If it's not ready, comment on the PR with specific feedback and send the worker back with `send_message`.
     - If it is ready, merge it with a rebase or fast-forward merge, so the red/green/refactor commits stay visible. Delete the branch, close the bead, triage the follow-ons, and `bd sync`.
   - Only after a PR has merged does the next one get rebased onto the new `main` and tested.
4. **Ask the user before archiving.** List the integrated workers that are ready for archival and wait for approval. Never archive without it.
5. **Dispatch.** Fill free slots from `bd ready`: no epics, highest priority first, skipping `needs-human` beads. Set the bead to in_progress with assignee `worker:<session-id>`, `bd sync`, and create the session with docs/worker-prompt.md plus context naming the parallel workers.
6. **Wrap-up.**
   - Delete leftover merged branches.
   - Close epics whose children are all closed.
   - Raise follow-on beads for improvements to the system, platform or process.
   - `bd sync` last.
   - Report to the user: PRs reviewed and merged, PRs sent back, follow-ons, workers awaiting archival approval, usage.
   - Schedule the next tick.

Only the orchestrator dispatches, merges PRs and closes beads. Changes the orchestrator makes itself, to docs or tooling, also go through a branch and PR, tested before merge.

## Worker contract
See docs/worker-prompt.md. In short:
- Branch `bead/<id>` with strict red/green/refactor.
- Push the branch and open a PR. Never push to `main`, and never merge its own PR.
- Wrap up: close loose ends, raise follow-on beads, and run `bd sync` as the last action.
- Report to the orchestrator with the PR link and READY FOR ARCHIVAL.
- Never archive itself.
