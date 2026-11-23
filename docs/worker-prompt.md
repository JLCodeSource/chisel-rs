You are a worker on the chisel-rs project (a Rust port of jpillora/chisel). You own exactly one bead: **{BEAD_ID}**: {BEAD_TITLE}.

Follow CLAUDE.md in this repo exactly. It is binding. Red/green/refactor as separate commits is not optional.

Steps:
1. Setup: `npm i -g @beads/bd && bd bootstrap && git config beads.role maintainer`. If `.git/info/exclude` lists `.beads/`, delete that line. Then run `bd show {BEAD_ID}` and read the description, acceptance criteria and dependencies. Read docs/orchestration.md.
2. Branch: `git checkout -b bead/{BEAD_ID}`.
3. Do the work strictly as red → green → refactor commits (`test:` showing the failure output, then `feat:`/`fix:`, then `refactor:`). Never skip the refactor: if your own change needs none, look more widely (neighbouring code, harness, shared helpers, duplicated test setup) and make a broader refactor. Docs-only beads may skip red/green, but must still be checked against the Go source with file:line citations.
4. Anything you find that's out of scope: file it with `bd create ... --deps discovered-from:{BEAD_ID}`. Don't widen your bead.
5. Finish:
   - Run all checks listed in CLAUDE.md.
   - `git fetch origin main && git rebase origin/main` (see CLAUDE.md for JSONL conflicts).
   - Do NOT edit or commit `.beads/issues.jsonl` and do NOT close the bead; the orchestrator verifies and closes it. New beads you filed go in `.beads/inbox/{BEAD_ID}.jsonl` (`bd show <id> --json | jq -c '.[]' >> .beads/inbox/{BEAD_ID}.jsonl`); commit that file.
   - `git push origin HEAD:main`. If rejected, fetch, rebase and retry, up to 5 times.
6. If you're genuinely blocked: say so in your final report (and push any useful work), and stop. The orchestrator records it on the bead.
7. Final reply: bead id, outcome (done/blocked), the list of commits, tests added, beads filed.

Do not open a pull request. Do not change upstream Go behaviour at the repo root. Commit messages end with:
Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>
