"""Black-box tests for scripts/commit-lint.

Each test builds a throwaway git repo, makes commits, and runs the script as a
subprocess over a before..after range, the way the CI workflow does.
"""

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from workflow_jobs import WORKFLOWS

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "commit-lint"
ZEROS = "0" * 40
# A red step's body, as AGENTS.md asks: the failing run, pasted.
RED_BODY = "Red:\n\n  test t::adds ... FAILED\n  assertion `left == right` failed"


class Repo:
    def __init__(self, path):
        self.path = path
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.email", "t@example.com")
        self.git("config", "user.name", "T")
        self.n = 0
        self.commit("chore: root", {"README.md": "x"})

    def git(self, *args):
        return subprocess.run(
            ["git", *args], cwd=self.path, check=True, capture_output=True, text=True
        ).stdout.strip()

    def commit(self, subject, files=None, author=None, body=None):
        self.n += 1
        for name, content in (files or {f"f{self.n}.txt": str(self.n)}).items():
            p = Path(self.path, name)
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(content + str(self.n))
        self.git("add", "-A")
        extra = ["--author", author] if author else []
        message = ["-m", body] if body else []
        self.git("commit", "-q", "-m", subject, *message, *extra)
        return self.head()

    def head(self):
        return self.git("rev-parse", "HEAD")

    def empty_commit(self, subject):
        """A commit whose tree is its parent's (git commit --allow-empty)."""
        self.git("commit", "-q", "--allow-empty", "-m", subject)
        return self.head()

    def write_commit(self, subject, name, body):
        """Commit name with exactly body, so a test controls what changes."""
        p = Path(self.path, name)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(body)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", subject)
        return self.head()

    def lint(self, before, after, *extra):
        return subprocess.run(
            [sys.executable, str(SCRIPT), before, after, *extra],
            cwd=self.path,
            capture_output=True,
            text=True,
        )


class CommitLintTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = Repo(self.tmp.name)
        self.base = self.repo.head()

    def run_range(self, *extra):
        return self.repo.lint(self.base, self.repo.head(), *extra)

    # --- subjects (hard failures) ---

    def test_good_subjects_pass(self):
        for s in ["test: a", "feat(rust): b", "fix!: c", "refactor: d",
                  "docs: e", "chore(beads): f", "ci: g"]:
            self.repo.commit(s, {"docs/x.md": s})
        r = self.run_range()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_unknown_type_fails(self):
        self.repo.commit("wip: stuff")
        r = self.run_range()
        self.assertEqual(r.returncode, 1)
        self.assertIn("::error", r.stdout)
        self.assertIn("wip: stuff", r.stdout)

    def test_missing_colon_space_fails(self):
        self.repo.commit("feat add thing")
        self.assertEqual(self.run_range().returncode, 1)

    def test_empty_description_fails(self):
        self.repo.commit("fix: ")
        self.assertEqual(self.run_range().returncode, 1)

    def test_long_subject_fails(self):
        self.repo.commit("docs: " + "x" * 100)
        r = self.run_range()
        self.assertEqual(r.returncode, 1)
        self.assertIn("100", r.stdout)

    def test_subject_up_to_100_chars_passes(self):
        # Existing main history (chore(beads) lines etc.) runs to ~93 chars.
        self.repo.commit("docs: " + "x" * 94)
        r = self.run_range()
        self.assertEqual(r.returncode, 0, r.stdout)

    # --- Dependabot exemption (author-based, not subject-based) ---

    BOT = "dependabot[bot] <49699333+dependabot[bot]@users.noreply.github.com>"
    BUMP = "Bump golang.org/x/net from 0.57.0 to 0.63.0"

    def test_dependabot_author_is_exempt_from_subject_rule(self):
        self.repo.commit(self.BUMP, author=self.BOT)
        r = self.run_range()
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_dependabot_bare_noreply_email_is_exempt(self):
        self.repo.commit(self.BUMP, author="dependabot[bot] <dependabot[bot]@users.noreply.github.com>")
        r = self.run_range()
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_non_bot_with_dependabot_subject_still_fails(self):
        self.repo.commit(self.BUMP)
        r = self.run_range()
        self.assertEqual(r.returncode, 1)
        self.assertIn("is not", r.stdout)

    def test_lookalike_author_is_not_exempt(self):
        self.repo.commit(self.BUMP, author="dependabot <evil@example.com>")
        self.assertEqual(self.run_range().returncode, 1)

    def test_bot_commits_do_not_mask_other_bad_subjects(self):
        self.repo.commit(self.BUMP, author=self.BOT)
        self.repo.commit("Update stuff")
        r = self.run_range()
        self.assertEqual(r.returncode, 1)
        self.assertIn("Update stuff", r.stdout)
        self.assertNotIn("Bump", r.stdout)

    def test_merge_commits_are_not_linted(self):
        self.repo.git("checkout", "-q", "-b", "side")
        self.repo.commit("docs: side", {"docs/s.md": "s"})
        self.repo.git("checkout", "-q", "main")
        self.repo.commit("docs: main", {"docs/m.md": "m"})
        self.repo.git("merge", "--no-ff", "-q", "-m", "Merge branch 'side'", "side")
        r = self.run_range()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_merge_without_its_own_changes_is_exempt(self):
        # "-s ours" records a merge whose tree is the first parent's: empty, but
        # merges are not linted, so it must not count as an empty commit.
        self.repo.git("checkout", "-q", "-b", "side")
        self.repo.commit("docs: side", {"docs/s.md": "s"})
        self.repo.git("checkout", "-q", "main")
        self.repo.git("merge", "--no-ff", "-q", "-s", "ours", "-m", "Merge branch 'side'", "side")
        r = self.run_range()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    # --- empty commits (hard failures; AGENTS.md forbids --allow-empty) ---

    def test_empty_commit_fails(self):
        sha = self.repo.empty_commit("docs: nothing changed")
        r = self.run_range()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("::error", r.stdout)
        self.assertIn(sha[:8], r.stdout)
        self.assertIn("empty commit", r.stdout)

    def test_empty_refactor_fails(self):
        self.repo.commit("feat: work", {"docs/w.md": "w"})
        sha = self.repo.empty_commit("refactor: nothing to do")
        r = self.run_range()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn(sha[:8], r.stdout)
        self.assertIn("empty commit", r.stdout)

    def test_whitespace_only_refactor_fails(self):
        # Formatting is enforced by cargo fmt and gofmt, so a refactor that only
        # moves whitespace fixes nothing real: churn, which AGENTS.md forbids.
        self.repo.write_commit("docs: add notes", "docs/n.md", "alpha\nbeta\n")
        sha = self.repo.write_commit("refactor: tidy notes", "docs/n.md", "alpha  \n    beta\n")
        r = self.run_range()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn(sha[:8], r.stdout)
        self.assertIn("only whitespace", r.stdout)

    def test_whitespace_only_change_is_fine_outside_refactor(self):
        # A chore: or style fix may legitimately be whitespace only (for
        # example stripping trailing spaces); only refactor: must be real.
        self.repo.write_commit("docs: add notes", "docs/n.md", "alpha  \nbeta\n")
        self.repo.write_commit("chore: strip trailing spaces", "docs/n.md", "alpha\nbeta\n")
        r = self.run_range()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_refactor_with_a_real_change_passes(self):
        self.repo.write_commit("docs: add notes", "docs/n.md", "alpha\nbeta\n")
        self.repo.write_commit("refactor: rename beta", "docs/n.md", "alpha\ngamma\n")
        r = self.run_range()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_empty_commit_fails_on_a_first_push(self):
        # BEFORE all zeros: the range falls back to commits since the base branch.
        self.repo.git("checkout", "-q", "-b", "topic")
        self.repo.empty_commit("docs: placeholder")
        r = self.repo.lint(ZEROS, self.repo.head())
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("empty commit", r.stdout)

    # --- TDD order (warnings) ---

    def test_feat_in_crates_without_test_warns(self):
        self.repo.commit("feat: thing", {"crates/core/src/lib.rs": "a"})
        self.repo.commit("refactor: tidy", {"crates/core/src/lib.rs": "b"})
        r = self.run_range()
        self.assertEqual(r.returncode, 0, r.stdout)
        self.assertIn("::warning", r.stdout)
        self.assertIn("no earlier test:", r.stdout)

    def test_feat_in_vendored_russh_without_test_warns(self):
        self.repo.commit("feat: patch", {"vendor/russh/src/lib.rs": "a"})
        self.assertIn("no earlier test:", self.run_range().stdout)

    def test_upstream_go_tree_needs_no_test(self):
        # upstream/chisel is jpillora's code: syncs and test seams there are not our TDD cycle
        self.repo.commit("fix: seam", {"upstream/chisel/main.go": "a"})
        self.assertNotIn("no earlier test:", self.run_range().stdout)

    def test_strict_turns_warnings_into_failures(self):
        self.repo.commit("fix: thing", {"conformance/a.go": "a"})
        self.assertEqual(self.run_range("--strict").returncode, 1)

    def test_test_before_feat_is_clean(self):
        self.repo.commit("test: red", {"crates/core/tests/t.rs": "a"}, body=RED_BODY)
        self.repo.commit("feat: green", {"crates/core/src/lib.rs": "a"})
        self.repo.commit("refactor: tidy", {"crates/core/src/lib.rs": "b"})
        r = self.run_range()
        self.assertEqual((r.returncode, r.stdout), (0, ""))

    def test_test_after_feat_still_warns(self):
        self.repo.commit("feat: green", {"crates/core/src/lib.rs": "a"})
        self.repo.commit("test: late", {"crates/core/tests/t.rs": "a"})
        self.repo.commit("refactor: tidy", {"crates/core/src/lib.rs": "b"})
        self.assertIn("no earlier test:", self.run_range().stdout)

    def test_markdown_and_other_paths_need_no_test(self):
        self.repo.commit("feat: docs", {"crates/core/README.md": "a"})
        self.repo.commit("fix: ci", {".github/workflows/x.yml": "a"})
        self.repo.commit("refactor: tidy", {"docs/a.md": "a"})
        self.assertNotIn("no earlier test:", self.run_range().stdout)

    def test_feat_without_any_refactor_warns(self):
        self.repo.commit("test: red", {"crates/core/tests/t.rs": "a"}, body=RED_BODY)
        self.repo.commit("feat: green", {"crates/core/src/lib.rs": "a"})
        r = self.run_range()
        self.assertEqual(r.returncode, 0)
        self.assertIn("no refactor:", r.stdout)

    def test_no_feat_means_no_refactor_warning(self):
        self.repo.commit("docs: a", {"docs/a.md": "a"})
        self.repo.commit("chore: b")
        self.assertEqual(self.run_range().stdout, "")

    # --- red step: a failure summary in the body (warnings) ---
    # The red step is the last test: commit before a feat:/fix: that touches code.

    def green(self):
        self.repo.commit("feat: green", {"crates/core/src/lib.rs": "g"})

    def test_red_test_without_a_failure_summary_warns(self):
        self.repo.commit("test: red", {"crates/core/tests/t.rs": "a"}, body="Adds a test.")
        self.green()
        r = self.run_range()
        self.assertEqual(r.returncode, 0, r.stdout)
        self.assertIn("::warning", r.stdout)
        self.assertIn("no failure summary", r.stdout)

    def test_red_test_with_no_body_warns(self):
        self.repo.commit("test: red", {"conformance/a_test.go": "a"})
        self.green()
        self.assertIn("no failure summary", self.run_range().stdout)

    def test_red_script_test_without_a_failure_summary_warns(self):
        self.repo.commit("test: red", {"scripts/test_x.py": "a"})
        self.green()
        self.assertIn("no failure summary", self.run_range().stdout)

    def test_red_test_with_a_failure_summary_is_clean(self):
        for body in (RED_BODY, "FAIL: test_x (AssertionError)", "thread 'x' panicked at a.rs:1",
                     "--- FAIL: TestX (0.01s)", "error[E0425]: cannot find value",
                     "trial_test.go:16:30: undefined: poller",
                     "requestlog_test.go:111: timed out after 5s waiting",
                     "Red, for the right reason (the server under test is the variable):",
                     "It is new.\nRed: the seams do not exist yet."):
            with self.subTest(body=body):
                self.repo.commit("test: red", {"crates/core/tests/t.rs": "a"}, body=body)
                self.green()
                self.assertNotIn("no failure summary", self.run_range().stdout)
                self.base = self.repo.head()

    def test_test_commit_outside_test_paths_needs_no_summary(self):
        self.repo.commit("test: fixture", {"fixtures/a.json": "a"})
        self.green()
        self.repo.commit("test: docs", {"crates/core/README.md": "a"})
        self.green()
        self.assertNotIn("no failure summary", self.run_range().stdout)

    def test_strict_turns_a_missing_failure_summary_into_a_failure(self):
        self.repo.commit("test: red", {"crates/core/tests/t.rs": "a"})
        self.green()
        self.assertEqual(self.run_range("--strict").returncode, 1)

    def test_a_summary_anywhere_in_the_cycle_covers_it(self):
        # #136: the red step, then corrections to its tests, then the green.
        self.repo.commit("test: red", {"scripts/test_x.py": "a"}, body=RED_BODY)
        self.repo.commit("test: fix the regex", {"scripts/test_x.py": "b"}, body="It never matched.")
        self.green()
        self.assertNotIn("no failure summary", self.run_range().stdout)

    def test_a_scripts_only_cycle_is_checked_too(self):
        self.repo.commit("test: red", {"scripts/test_x.py": "a"})
        self.repo.commit("feat: green", {"scripts/x": "a"})
        self.assertIn("no failure summary", self.run_range().stdout)

    def test_test_commit_with_no_green_after_it_needs_no_summary(self):
        # New passing tests or harness work: nothing went red, so nothing to paste.
        self.repo.commit("test: more cases", {"crates/core/tests/t.rs": "a"})
        self.assertNotIn("no failure summary", self.run_range().stdout)

    def test_a_test_fix_after_the_green_needs_no_summary(self):
        # AGENTS.md: a wrong test is fixed in its own test: commit, with the reason.
        self.repo.commit("test: red", {"crates/core/tests/t.rs": "a"}, body=RED_BODY)
        self.green()
        self.repo.commit("test: fix the port", {"crates/core/tests/t.rs": "b"}, body="Uses a free port.")
        self.assertNotIn("no failure summary", self.run_range().stdout)

    def test_only_the_last_test_before_the_green_is_the_red_step(self):
        first = self.repo.commit("test: fuzz targets", {"crates/core/tests/f.rs": "a"}, body="Seeds.")
        self.repo.commit("docs: fuzzing", {"docs/f.md": "a"})
        last = self.repo.commit("test: red", {"crates/core/tests/t.rs": "a"}, body="Adds it.")
        self.green()
        out = self.run_range().stdout
        self.assertIn(last[:8], out)
        self.assertNotIn(first[:8], out)

    # --- range resolution ---

    def test_first_push_uses_commits_since_base_branch(self):
        self.repo.git("checkout", "-q", "-b", "topic")
        self.repo.commit("bad subject")
        after = self.repo.head()
        r = self.repo.lint(ZEROS, after, "--base-branch", "main")
        self.assertEqual(r.returncode, 1)
        self.assertIn("bad subject", r.stdout)

    def test_first_push_ignores_older_history(self):
        # An old bad commit before the base branch tip must not be flagged.
        self.repo.commit("old junk")
        self.repo.git("checkout", "-q", "-b", "topic")
        self.repo.commit("docs: ok", {"docs/a.md": "a"})
        after = self.repo.head()
        r = self.repo.lint(ZEROS, after, "--base-branch", "main")
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_first_push_defaults_to_commits_since_dev(self):
        # Work branches from dev (crs-1zz): dev's commits not yet released to main are not
        # the new branch's, so with no --base-branch they must not be flagged.
        self.repo.git("checkout", "-q", "-b", "dev")
        self.repo.commit("unreleased junk on dev")
        self.repo.git("checkout", "-q", "-b", "topic")
        self.repo.commit("docs: ok", {"docs/a.md": "a"})
        after = self.repo.head()
        r = self.repo.lint(ZEROS, after)
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_default_branch_is_an_alias_of_base_branch(self):
        self.repo.git("checkout", "-q", "-b", "topic")
        self.repo.commit("bad subject")
        r = self.repo.lint(ZEROS, self.repo.head(), "--default-branch", "main")
        self.assertEqual(r.returncode, 1)
        self.assertIn("bad subject", r.stdout)

    def test_force_push_with_unknown_before_falls_back(self):
        self.repo.git("checkout", "-q", "-b", "topic")
        self.repo.commit("bad subject")
        after = self.repo.head()
        r = self.repo.lint("1" * 40, after, "--base-branch", "main")
        self.assertEqual(r.returncode, 1)
        self.assertIn("bad subject", r.stdout)

    def test_force_push_rewrite_uses_merge_base(self):
        self.repo.commit("docs: kept", {"docs/k.md": "k"})
        fork = self.repo.head()
        old = self.repo.commit("docs: old tip", {"docs/o.md": "o"})
        self.repo.git("reset", "-q", "--hard", fork)
        self.repo.commit("wip: rewritten")
        after = self.repo.head()
        r = self.repo.lint(old, after)
        self.assertEqual(r.returncode, 1)
        self.assertIn("wip: rewritten", r.stdout)
        self.assertNotIn("docs: kept", r.stdout)

    def test_empty_range_is_ok(self):
        head = self.repo.head()
        self.assertEqual(self.repo.lint(head, head).returncode, 0)


class WorkflowTest(unittest.TestCase):
    """The CI workflow lints pull requests too, over base..head (crs-8wt)."""

    def setUp(self):
        self.workflow = (WORKFLOWS / "commit-lint.yml").read_text()

    def test_runs_on_pull_requests(self):
        on = self.workflow.split("\npermissions:", 1)[0]
        self.assertIn("\n  pull_request:", on)
        self.assertIn("\n  push:", on)

    def test_lints_a_pull_request_over_base_to_head(self):
        self.assertIn("github.event.pull_request.base.sha", self.workflow)
        self.assertIn("github.event.pull_request.head.sha", self.workflow)


if __name__ == "__main__":
    unittest.main()
