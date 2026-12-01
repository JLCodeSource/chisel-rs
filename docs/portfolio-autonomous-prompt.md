# Portfolio autonomous prompt

> **Superseded 2026-12-01.** Each project now has its own beads database and `bd` picks it from the repo; nothing should move into the portfolio database. Use `docs/autonomous-prompt.md`.

A generic prompt for any session in any project that must (1) switch to the portfolio beads database and (2) keep working while the user is away, without running on credit. Replace `<PROJECT>` and `<RETURN DATE>` before pasting. For chisel-rs workers prefer the fuller `docs/autonomous-prompt.md`.

Cautions:
- The "never on credit" section only works if the session sees a usage notice. The reliable guard is a hard spending cap in the account settings.
- Each session needs its routine commands pre-allowed in its project settings, or it stops at the first permission prompt with nobody to approve it. chisel-rs has `.claude/settings.json`; other projects need their own.
- Other projects' beads must be imported into `~/beads` once, by the user or the orchestrator, with a before-and-after count check. Sessions must not import them themselves: merging shared data once already lost closed beads.

---

You are moving to the portfolio beads database, then working unattended until <RETURN DATE>. Nobody will answer questions.

## 1. Switch beads (do this first, then continue)
- Beads live in ~/beads/.beads (remote: refs/dolt/data on github.com/JLCodeSource/beads). Use only the `bd` wrapper (~/.local/bin/bd). It works from any directory, but runs Docker, so run it outside Claude's bash sandbox.
- Stop using any older beads location, JSONL file or `.beads/` directory in the repo. Do not delete them.
- The database is shared. Every bead for this project carries the label `project:<PROJECT>`. Filter by it (`bd ready --label project:<PROJECT>`) and add `-l project:<PROJECT>` to every `bd create`.
- Run `bd list --label project:<PROJECT>`. If this project's beads are there, do not import anything. If they are missing, leave a note for the user, do not migrate them yourself, and stop.
- `bd sync` after every meaningful change and as your last action. After any sync, check that beads you closed are still closed.

## 2. While the user is away
- Follow this repo's AGENTS.md (it wins on conflicts, including red -> green -> refactor if it requires it). Work in priority order from `bd ready`. One bead, one branch, one PR, with the bead id in the title.
- Never merge your own PR, push to the default branch, force-push shared branches, or delete anything you didn't create. If a task needs that, mark its bead `blocked` with what you need, and take the next one.
- No bead, no work: file a bead before starting anything new.
- Keep state in beads, not in repo files: `bd update <id> --append-notes "HANDOFF: current task; next three steps; open branches/PRs; half-done items"`. Update it before long operations and when you finish a task. On resume, read that note and `bd list --status in_progress`; don't re-plan.
- Run tests and lint locally first and push only when they pass; batch commits so each push triggers one CI run. Read only what you need.

## 3. Never run on credit
- If you see "using usage credits", a rate-limit or usage-limit message, or any sign you are over your plan's allowance: finish the current commit, push, write the HANDOFF note, run `bd sync`, then stop and do nothing until the allowance resets. Resume afterwards from the handoff note.
- Also pause when you are near the limit (about 80% of the 5-hour window or the weekly cap).

## 4. When you finish
- Out of planned work: take the highest-value ready bead, or raise beads for tests, docs and tech debt. Final report: PR links, what is in progress, what is blocked, what to review first. `bd sync` last, then say READY FOR ARCHIVAL. Never end or archive your own session.
