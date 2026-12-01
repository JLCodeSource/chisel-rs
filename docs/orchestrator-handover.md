# Orchestrator handover (2026-11-24)

> **Note 2026-12-01:** beads have since moved to chisel-rs's own database (see AGENTS.md); the portfolio and `--label project:chisel-rs` details below are historical.

Read this after AGENTS.md and docs/orchestration.md. It carries what the previous (cloud) orchestrator learned, so nothing is lost in the move to local sessions. Delete or fold it into orchestration.md once the open items below are closed.

## Where the project stands
- Port of jpillora/chisel to Rust, wire-compatible. Phases: MVP, viable, parity, interop. Phase 0 (spikes, protocol spec) and Phase 2 (MVP) are done; most of Phase 3 is done.
- Rust workspace `crates/{core,tunnel,client,server,cli}` has: TCP forward, reverse, stdio, SOCKS5 (TCP), TLS (rustls), auth/ACL, fingerprint verification, Go-compatible keys, reconnect/backoff, signals/shutdown, `--proxy`/`--header`/`--hostname`/`--sni`.
- russh is a patched copy at `vendor/russh` (0.65.4); patches are listed in `CHISEL_PATCHES.md`.
- Conformance: `make ratchet` (~15s, four combos in parallel with per-combo port ranges; `COMBO=` and `RUN=` filter). Expectations files only ever grow. `make coverage` exists. The behaviour catalogue covers 100 of 116 items.
- Next beads, roughly: crs-05d.7, crs-mxb, crs-3j8, crs-59x.11, the rest of crs-05d.5, UDP, ACLs. Use `bd ready --label project:chisel-rs`.

## What the user wants (non-negotiable)
- Strict red -> green -> refactor as separate commits. The refactor is never skipped; if the touched code needs none, refactor more widely.
- One long-running Opus orchestrator, Sonnet workers, one bead each. Keep running while the subscription allowance lasts, **never on credit**.
- Every bead is a branch `bead/<id>` plus a PR. The orchestrator reviews as an expert coder, decides whether a wider refactor is needed, runs the full checks on the rebased branch, merges, deletes the branch, then closes the bead.
- Every session ends with: close loose ends, raise follow-on beads, `bd sync` last, report READY FOR ARCHIVAL. **No archiving or ending a session without the user's approval.**
- Beads data lives outside every repo. One portfolio database for all projects. No npm on the user's machine (Docker wrapper), no paid DoltHub, use the `gh` login over HTTPS (not SSH).
- Do not route around beads' design. (The user was angry when a JSONL file in the repo and pushes to `main` were used as workarounds.)

## Learnings and traps
- **Lost bead closes:** merging a shared JSONL lost workers' closes and four beads (crs-550, crs-jfk, crs-z34, crs-zsq; restored from history). That is why `bd sync` is each session's last action, and why the file is gone. After any sync, check that closed beads are still closed.
- **Fixed-port flake:** a test using port 8000 gave false passes. Three expectation lines were removed for that reason (crs-59x.14 allowed exactly those), then re-added as genuine passes by crs-05d.6; crs-d25 added a portguard test against literal ports. Never use literal ports in tests.
- **Cloud limits (why we moved local):** the cloud git proxy refuses pushes to `refs/dolt/*` (403, crs-312); pulls work. Branch deletion via git or API was blocked there. No laptop folder was ever offered to cloud sessions. Don't retry these.
- **Usage guard:** read rate-limit info each tick (five_hour and seven_day windows, and whether overage is in use). Pause dispatch above 80% of the 5-hour window or the weekly cap (the trigger defaulted to 60%; the user hasn't confirmed). Overage was once enabled: the user chose to wait for the reset instead of paying. One worker at a time was the weekly pacing; the new cap is two.
- **Empty repo:** Dolt needs the remote repo to have a branch; the setup script handles it. `gh repo create` is not available to cloud sessions.
- **CI:** workflows are CI (upstream Go, plus a codespell job), Rust, Conformance and Commit lint. On 2026-11-24 earlier runs on `main` failed with "recent account payments have failed or your spending limit needs to be increased" (no job started); runs from 22:09 onward did start. If CI shows failures with zero steps, it's billing, not code. Check before debugging.
- **Spelling job:** `.codespellrc` now skips `Cargo.lock` and `vendor`, and allows `fo` (RFC 4648 test vector).
- **Windows CI is red on `main`:** `TestFixtureKeysCLI` (builds `chisel` without `.exe`) and `TestFixtureKeysRegenerates` (`fixtures/keys.json` "stale", probably CRLF) fail in `share/ccrypto/fixtures_test.go`. Not caused by any recent PR. File a bead; fix with red/green/refactor.
- **Commit trailers:** workers end commits with `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`; the orchestrator uses its own model name. PR bodies end with the Claude Code line.
- The laptop has no git identity configured; PR #10 was committed with the name and email from the `gh` login for that one commit. The user may want to set it.

## Beads wrapper
- `~/.local/bin/bd` runs image `beads-cli:1.3.4` in Docker with `BEADS_DIR=/beads/.beads` (`~/beads`) and the token from `gh auth token` (never on disk). The database was initialised in stealth mode with prefix `pf`; remote `git+https://github.com/JLCodeSource/beads`. 125 beads were imported with label `project:chisel-rs`.
- `bd compact` / `flatten` / `gc` shrink the database; the user agreed to periodic `bd compact` in the tick.

## First actions for the new orchestrator
1. `bd list --label project:chisel-rs` to confirm `bd` works; then close crs-312 (cloud push refused; no longer relevant since sessions run locally) and `bd sync`. Show the user the push landed.
2. File beads (label `project:chisel-rs`): the Windows fixture failures; periodic `bd compact` in the tick if not already done.
3. Ask the user which permission mode workers run in, and test the worker launch command in docs/orchestration.md with one worker before relying on it.
4. Then run the tick loop.

## Open questions for the user
- Weekly allowance cap (default 60%).
- crs-xaa and crs-3r7: upstream actions that need the user's approval before anything is done.
- Stale remote branch `process/pr-workflow`: delete it, and consider enabling "Automatically delete head branches" on the repo.
- Retire the old cloud orchestrator session after the user approves (it also holds an unpushed note on crs-312 in a throwaway container: redo it from here).
