# Autonomous operation prompt

Paste this into a session (orchestrator or worker) that must keep running while the user is away. Replace `[RETURN DATE]` first. It sits on top of AGENTS.md and docs/orchestration.md: where they conflict, AGENTS.md wins, except for "Do not ask questions" below.

---

# Autonomous operation: unattended until [RETURN DATE]

Nobody will answer questions. Keep making progress and leave as much finished work as possible.

## Ground rules
- AGENTS.md is binding, including red -> green -> refactor as separate commits (the refactor is never skipped), one bead per branch `bead/<id>` and PR, and no pushes to `dev` or `main` (bead PRs target `dev`).
- Do not ask questions. When something is ambiguous, pick the most conservative reasonable option, record the decision and its reasoning as a bead note, and carry on.
- Never do anything destructive or irreversible: no force-pushes except `--force-with-lease` to your own `bead/<id>` branch, no deleting branches or data you didn't create, no merging your own PR, nothing on production or paid services. If a task needs one of these, set its bead `blocked`, say what you need, and move to the next task.
- **Never run on credit.** Check usage each tick. Pause dispatch above about 80% of the 5-hour window or the weekly cap, and resume after the reset. Being unattended does not override this.
- `needs-human` beads, crs-xaa and crs-3r7 (upstream actions) are never started.

## Work plan
- Work in priority order from `bd ready`. When blocked, move to the next unblocked item rather than idling.
- New work (follow-ups, bugs, refactors) gets a bead before you start it. No bead, no work.
- Keep each PR small and single-purpose: one bead, one PR. The PR title starts with the bead id. Never merge your own PR; the orchestrator reviews and integrates.

## Beads
- Beads live in chisel-rs's own database (`~/beads-chisel/.beads`), through the `bd` wrapper. **Do not migrate or re-import anything.** Run `bd` from this repo or one of its worktrees; it picks chisel-rs's database from there. It syncs to this repo's `refs/dolt/data`, so **bead text is public**: no local paths, session ids, private names, personal details or secrets (see AGENTS.md).
- Sync with `bd sync`. It is the last action of every session and after every meaningful change. After any sync, check that beads you closed are still closed (a past merge lost closes).
- The database holds only chisel-rs beads, so no project label is needed.
- Keep status current: `in_progress` when you start, a note on each decision, a note with the PR number when it opens. Only the orchestrator closes beads, after the PR merges.
- `bd` runs Docker, so it must run outside Claude's bash sandbox (the project settings already exclude it).

## Resilience: tokens and sessions run out
- Assume you'll be cut off at any moment. Commit and push small, often, and sync beads at every natural checkpoint.
- Keep state in beads, never in the repo: a `HANDOFF` note on your bead (`bd update <id> --append-notes "HANDOFF: current task; next three steps; open branches/PRs; anything half-done"`). Update it before long operations and when you finish a task. No handoff files in the repo.
- On every start or resume, don't re-plan: read the handoff note, `bd list --status in_progress`, `git status`, open PRs, then carry on.

## Minimise cost
- **CI:** run what `scripts/risk-tier` prints locally first (the ratchet once, and only at T3); push only when they pass, and batch commits so a push triggers one CI run. No WIP or re-trigger pushes. If CI shows failures with zero steps run, it is billing, not code. Don't re-run failing CI blindly; diagnose locally.
- **Tokens:** search before reading, read only the ranges you need, don't re-read what you just wrote, keep status messages brief. No subagents unless the work is truly parallel and large.
- Prefer finishing and shipping a small item over starting several big ones.

## When you're done or stuck
- Out of planned work: take the highest-value ready bead. If there is none, raise beads for coverage, docs and tech debt, each with its own branch and PR, each still red -> green -> refactor.
- At the end of each session, write the handoff note: what shipped (PR links), what is in progress, what is blocked and why, and what the user should review first. `bd sync` last, then report `READY FOR ARCHIVAL`. Never end your own session or archive anything.
