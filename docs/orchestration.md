# Orchestration

One long-running **orchestrator** session (Opus) dispatches beads to **worker** sessions (Sonnet), one bead per worker. It then integrates their pull requests one at a time, as expert coder and code reviewer.

Every session runs locally on the maintainer's laptop (see "Where sessions run" in AGENTS.md), started with Remote Control so it shows up in the Claude app.

## Starting the orchestrator
In a terminal on the laptop:
```bash
cd ~/code/JLCodeSource/chisel-rs && claude --remote-control
```
Then tell it to act as the chisel-rs orchestrator per this file, and to self-pace its ticks with `/loop`.

## Launching a worker
Each worker runs in its own tmux window, in its own worktree, so the orchestrator can start it, message it, and later end it:
```bash
id=<bead-id>
git -C ~/code/JLCodeSource/chisel-rs fetch origin
git -C ~/code/JLCodeSource/chisel-rs worktree add ~/code/JLCodeSource/chisel-rs-wt/$id -b bead/$id origin/main
sed -e "s/{BEAD_ID}/$id/g" -e "s/{BEAD_TITLE}/<title>/" docs/worker-prompt.md > ~/code/JLCodeSource/chisel-rs-wt/$id.prompt
win=${id//./_}   # tmux reads "crs-05d.7" as window "crs-05d", pane 7, so the window name has no dots
tmux new-window -d -n "$win" -c ~/code/JLCodeSource/chisel-rs-wt/$id \
  "claude --model sonnet --permission-mode default \"\$(cat ~/code/JLCodeSource/chisel-rs-wt/$id.prompt)\""
```
- Run it inside the tmux session `chisel` (`tmux new-session -d -s chisel` if it doesn't exist).
- Workers run in default permission mode, set explicitly: the user's own config may default to auto mode. The project's `.claude/settings.json` allowlist covers the routine commands; a worktree gets it from `origin/main`.
- Do not pass `--remote-control`. It takes an optional session name and swallows the prompt argument (session creation then fails with a 400). Follow workers through tmux, their bead notes and their PRs. Retest before adding it back.
- To send a worker a message: `tmux send-keys -t chisel:$win '<message>' Enter`. For a long or multi-line message, `tmux load-buffer <file>`, then `tmux paste-buffer -t chisel:$win`, then `tmux send-keys -t chisel:$win Enter`.
- To read where it is: `tmux capture-pane -p -t chisel:$win | tail -40`, its bead notes, and its PR.
- A worker stopped at a permission dialog can't take a message: the dialog takes the keystrokes. Approvals are the user's. `Escape` declines the dialog, which is safe.
- Check each worker's pane for "using usage credits" every tick. If it shows, stop sending work to workers until the allowance resets.
- Ending a worker (only after the user approves): `tmux kill-window -t chisel:$win`, then `git -C ~/code/JLCodeSource/chisel-rs worktree remove ~/code/JLCodeSource/chisel-rs-wt/$id` and delete the prompt file.
- `bd` works from any directory (the wrapper runs from `/beads`), but it runs Docker, so Claude sessions must run it outside the bash sandbox (the project settings exclude it).

## Orchestrator tick (about every 30 min)
1. **Usage guard.**
   - Check usage (`/usage`). If a limit is reached, or extra usage would be needed, do nothing and wait until just after the reset. Never run on credit.
   - Respect the user's weekly cap, and pause dispatch above about 80% of the 5-hour window. The user runs other sessions on the same allowance.
2. **Sync.** `bd sync`, and `git fetch origin` in the main clone.
3. **Integrate open PRs, one at a time, oldest first.** For each PR whose bead carries a `READY FOR ARCHIVAL` note:
   - **Review** the diff as a senior reviewer:
     - correctness and parity with the Go reference;
     - the red (`test:` with failure output) → green → refactor history, with refactor mandatory;
     - any weakened, skipped or deleted assertions, and any removed expectation lines;
     - test quality, naming and structure.
   - **Assess integration.** Does it fit the surrounding code? Does it duplicate something? Does landing it call for a wider refactoring? Do small refactors as a commit on the branch before merging. Larger ones become a bead.
   - **Refactors handed up.** If the PR has a "Refactor handed up" section, review that code in depth and do the refactor on the branch before merging; if it is too large for this PR, raise a bead and send the cycle back for a smaller real refactor.
   - **Test before merging.** In the main clone, check out the branch, rebase it on the latest `main`, and run the full checks:
     - at the repo root: `cargo fmt --check`, clippy `--all-targets -D warnings`, and test (`CARGO_BUILD_JOBS=4`: the machine is shared);
     - in `conformance/`: `go test ./...` in a clean env;
     - `go test ./...` in `upstream/chisel/`, if the Go original was touched;
     - `make ratchet` twice;
     - the `scripts/` unittests;
     - commit-lint.
   - **Decide.**
     - If it's not ready, comment on the PR with specific feedback, add a note to the bead, and send the worker back with `tmux send-keys` (see "Launching a worker").
     - If it is ready, merge it with a merge commit (`merge_method=merge`; never rebase-merge or squash), so the red/green/refactor commits stay visible with their original SHAs. Delete the branch, close the bead, triage the follow-ons, and `bd sync`.
   - Only after a PR has merged does the next one get rebased onto the new `main` and tested.
4. **Ask the user before ending workers.** List the integrated workers that are ready for archival and wait for approval. Never end a worker session without it.
5. **Dispatch.** Fill free slots (at most two workers) from `bd ready --label project:chisel-rs`: no epics, highest priority first, skipping `needs-human` beads. Set the bead to in_progress with assignee `worker:<bead-id>`, `bd sync`, and launch the worker as above, adding context that names the parallel workers.
6. **Wrap-up.**
   - Delete leftover merged branches, and remove worktrees of ended workers (`git worktree prune`).
   - Close epics whose children are all closed.
   - Every few ticks, compact old closed beads (`bd compact`).
   - Raise follow-on beads for improvements to the system, platform or process.
   - `bd sync` last.
   - Report to the user: PRs reviewed and merged, PRs sent back, follow-ons, workers awaiting approval to end, usage.

Only the orchestrator dispatches, merges PRs and closes beads. Changes the orchestrator makes itself, to docs or tooling, also go through a branch and PR, tested before merge.

## Worker contract
See docs/worker-prompt.md. In short:
- Work only in its own worktree, on `bead/<id>`, with strict red/green/refactor.
- Push the branch (a local branch named `bead/<id>`, pushed by name: `git branch -f bead/<id> HEAD && git push -u origin bead/<id>`, later `git push --force-with-lease origin bead/<id>`; never `HEAD:refs/heads/...`, which the allowlist doesn't match) and open a PR. Never push to `main`, and never merge its own PR.
- Wrap up: close loose ends, raise follow-on beads, and run `bd sync` as the last action.
- Report in the PR body and as a bead note ending `READY FOR ARCHIVAL`.
- Never end its own session.
