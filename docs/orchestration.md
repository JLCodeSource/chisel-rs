# Orchestration

One long-running **orchestrator** session dispatches beads to **worker** sessions, one bead per worker, up to 3 at a time.

## Orchestrator loop
1. `git pull`, `bd bootstrap`/`bd import`, then `bd ready --json`, excluding epics.
2. For each free slot (max 3 in flight), take the highest-priority ready bead and:
   - `bd update <id> --status in_progress --assignee worker:<session-id>`, export, commit and push `chore(beads): dispatch <id>`.
   - Create a worker session (Sonnet) with the worker prompt below.
3. When a worker finishes, check that the bead is closed on `main`, that CI/tests are green and that the commits show red→green→refactor. If so, archive the worker. If not, send it back with feedback, or reopen the bead and re-dispatch.
4. Close epics whose children are all closed. Repeat.

Only the orchestrator moves beads to `in_progress`. Workers only close their own bead and create new discovered beads.

## Worker contract
- Branch `bead/<id>`, working strictly to the TDD rules in CLAUDE.md.
- Finish by rebasing onto `origin/main`, running the full checks and fast-forward pushing to `main`, retrying the rebase if main moved.
- Close the bead in beads, export, commit, push. Reply with a summary: commits, tests added, beads filed.
- If blocked, don't guess: `bd update <id> --notes "BLOCKED: ..."` and push, then report.

## Beads file ownership
Only the orchestrator commits `.beads/issues.jsonl`. Concurrent worker edits lost beads in rebases (crs-550, crs-jfk, crs-z34, crs-zsq had to be restored from history). Workers put new beads in `.beads/inbox/<bead-id>.jsonl`. On every tick the orchestrator imports and deletes the inbox files, closes verified beads, exports, and checks that no id has disappeared since the last export.
