# Orchestration

One long-running **orchestrator** session (Opus) dispatches beads to **worker** sessions (Sonnet), one bead per worker, up to 3 working at a time.

## Orchestrator tick (about every 30 min, via send_later)
1. **Usage guard.** Read the latest rate-limit info. If the 5-hour or 7-day window is rejected, dispatch nothing and schedule the next tick just after the reset. Overage is disabled and is never worked around. Above about 85% of the 5-hour window, dispatch at most one worker (the user runs other sessions on the same allowance).
2. **Sync and tidy.** Delete remote branches whose commits are all on `main` (never unmerged ones). `git pull --rebase`, then `scripts/beads-sync`. It imports `.beads/issues.jsonl`, imports and deletes every `.beads/inbox/*.jsonl`, restores any bead id that ever appeared in `issues.jsonl` in git history but is missing now (from the newest commit that had it), exports `.beads/issues.jsonl` and prints `imported/restored/total`. Safe to repeat. Commit the result. Tests: `python3 -m unittest scripts/test_beads_sync.py`.
3. **Review each worker that reports READY FOR ARCHIVAL.**
   - Read its commits: red (`test:` with failure output) → green → refactor (mandatory).
   - Inspect any later `test:` commit that changes assertions, to rule out a weakening.
   - Run the checks yourself: conformance in a clean env plus `make ratchet`; `cargo fmt --check`, `clippy --all-targets -D warnings` and `cargo test` in rust/; root Go tests if touched.
   - If it passes, close the bead. If not, send it back with specific feedback.
   - Triage the follow-on beads it raised.
4. **Ask the user before archiving.** List the reviewed workers that are ready for archival and wait for the user's approval. Never archive without it.
5. **Dispatch.** Fill free working slots from `bd ready` (no epics, highest priority first, skip `needs-human` beads). Mark the bead in_progress, push, create the session with docs/worker-prompt.md plus context naming the parallel workers, and record `worker:<session-id>` as assignee.
6. **Wrap-up.** Close epics whose children are all closed. Raise follow-on beads for improvements to the system, platform or process. Export and push beads. Report to the user: what was verified, what was closed, follow-ons, workers awaiting archival approval, usage. Then schedule the next tick.

Only the orchestrator moves beads to in_progress or closed.

## Worker contract
See docs/worker-prompt.md. In short:
- Work on branch `bead/<id>` with strict red/green/refactor.
- Rebase and push to main.
- Never touch `.beads/issues.jsonl`; put new beads in `.beads/inbox/<id>.jsonl`.
- Wrap up: close loose ends, raise follow-on beads for system/platform improvements and wider refactorings, push.
- Report to the orchestrator with READY FOR ARCHIVAL.
- Never archive itself.

## Beads file ownership
Only the orchestrator commits `.beads/issues.jsonl`. Concurrent worker edits lost beads in rebases (crs-550, crs-jfk, crs-z34 and crs-zsq had to be restored from history). Workers put new beads in `.beads/inbox/<bead-id>.jsonl`.
