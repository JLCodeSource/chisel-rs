"""Black-box tests for scripts/upstream-sync (bead crs-cl3.4), over throwaway git repositories.

A fake upstream has tags v1.0.0, v1.1.0 and a v1.2.0-rc1 prerelease. A fake fork holds upstream
v1.0.0 under upstream/chisel/ (moved there in its own commit, like ours), without upstream's
README.md (a file "not kept here"), and an UPSTREAM.md naming v1.0.0. The script is pointed at
the fake upstream with --url.
"""

import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from workflow_jobs import WORKFLOWS

SCRIPT = Path(__file__).resolve().parent / "upstream-sync"
ENV = {**os.environ, "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.invalid",
       "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.invalid",
       "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}


def git(cwd, *args):
    return subprocess.run(["git", *args], cwd=cwd, env=ENV, check=True,
                          capture_output=True, text=True).stdout.strip()


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


class Repos(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.up, self.fork = base / "upstream", base / "fork"

        self.up.mkdir()
        git(self.up, "init", "-q", "-b", "master")
        write(self.up / "main.go", "package main // v1.0\n")
        write(self.up / "README.md", "chisel\n")
        git(self.up, "add", "-A")
        git(self.up, "commit", "-qm", "v1.0.0")
        git(self.up, "tag", "v1.0.0")
        self.v100 = git(self.up, "rev-parse", "HEAD")

        git(base, "clone", "-q", str(self.up), str(self.fork))
        git(self.fork, "remote", "remove", "origin")
        (self.fork / "upstream" / "chisel").mkdir(parents=True)
        git(self.fork, "mv", "main.go", "upstream/chisel/main.go")
        git(self.fork, "rm", "-q", "README.md")
        write(self.fork / "UPSTREAM.md",
              f"# Syncing\n\nCurrent upstream: `v1.0.0` (`{self.v100}`)\n")
        git(self.fork, "add", "-A")
        git(self.fork, "commit", "-qm", "move the Go original to upstream/chisel")
        git(self.fork, "branch", "-q", "-M", "main")
        git(self.fork, "switch", "-q", "-c", "bead/sync")

    def upstream_release(self, tag, main_go=None, readme=None):
        if main_go is not None:
            write(self.up / "main.go", main_go)
        if readme is not None:
            write(self.up / "README.md", readme)
        write(self.up / f"CHANGES-{tag}", tag + "\n")
        git(self.up, "add", "-A")
        git(self.up, "commit", "-qm", tag)
        git(self.up, "tag", tag)
        return git(self.up, "rev-parse", "HEAD")

    def sync(self, *args):
        return subprocess.run([sys.executable, str(SCRIPT), "--url", str(self.up), *args],
                              cwd=self.fork, env=ENV, capture_output=True, text=True)

    def upstream_md(self):
        return (self.fork / "UPSTREAM.md").read_text()


class Merge(Repos):
    def test_a_clean_release_merges_under_upstream_chisel_and_is_recorded(self):
        sha = self.upstream_release("v1.1.0", main_go="package main // v1.1\n")
        r = self.sync("v1.1.0")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual((self.fork / "upstream/chisel/main.go").read_text(), "package main // v1.1\n")
        self.assertTrue((self.fork / "upstream/chisel/CHANGES-v1.1.0").exists())
        self.assertFalse((self.fork / "main.go").exists(), "merged at the root, not the subtree")
        self.assertIn(f"Current upstream: `v1.1.0` (`{sha}`)", self.upstream_md())
        self.assertEqual(git(self.fork, "log", "-1", "--format=%s"),
                         "Merge upstream jpillora/chisel v1.1.0")
        self.assertEqual(len(git(self.fork, "log", "-1", "--format=%P").split()), 2, "a merge commit")
        self.assertEqual(git(self.fork, "status", "--porcelain"), "")
        self.assertIn("docs/upstream-sync.md", r.stdout)

    def test_a_conflict_stops_with_the_files_and_the_merge_in_progress(self):
        write(self.fork / "upstream/chisel/main.go", "package main // ours\n")
        git(self.fork, "commit", "-qam", "our edit to an upstream file")
        self.upstream_release("v1.1.0", main_go="package main // v1.1\n")
        r = self.sync("v1.1.0")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("upstream/chisel/main.go", r.stdout)
        self.assertTrue((self.fork / ".git" / "MERGE_HEAD").exists())
        self.assertIn("`v1.1.0`", self.upstream_md(), "the new base is staged with the merge")

    def test_a_change_to_a_file_not_kept_here_is_a_conflict_with_advice(self):
        self.upstream_release("v1.1.0", readme="chisel, new docs\n")
        r = self.sync("v1.1.0")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("README.md", r.stdout)
        self.assertIn("not kept here", r.stdout)

    def test_already_up_to_date_changes_nothing(self):
        head = git(self.fork, "rev-parse", "HEAD")
        r = self.sync("v1.0.0")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("already", r.stdout)
        self.assertEqual(git(self.fork, "rev-parse", "HEAD"), head)


class Refusals(Repos):
    def test_refuses_a_dirty_tree(self):
        self.upstream_release("v1.1.0", main_go="package main // v1.1\n")
        write(self.fork / "upstream/chisel/main.go", "package main // uncommitted\n")
        r = self.sync("v1.1.0")
        self.assertEqual(r.returncode, 2)
        self.assertIn("uncommitted", r.stderr)

    def test_refuses_the_integration_branches(self):
        # main takes release merges, dev bead PRs (crs-1zz), master is upstream's old name:
        # a sync lands on any of them only through a reviewed bead PR.
        self.upstream_release("v1.1.0", main_go="package main // v1.1\n")
        for branch in ("main", "dev", "master"):
            with self.subTest(branch=branch):
                git(self.fork, "switch", "-q", "-C", branch)
                r = self.sync("v1.1.0")
                self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
                self.assertIn(f"never on {branch}", r.stderr)

    def test_refuses_an_older_or_unrelated_tag(self):
        self.upstream_release("v1.1.0", main_go="package main // v1.1\n")
        self.assertEqual(self.sync("v1.1.0").returncode, 0)
        git(self.up, "switch", "-q", "--detach", "v1.0.0")
        write(self.up / "side.go", "x\n")
        git(self.up, "add", "-A")
        git(self.up, "commit", "-qm", "side")
        git(self.up, "tag", "v1.0.1")
        r = self.sync("v1.0.1")
        self.assertEqual(r.returncode, 2)
        self.assertIn("does not contain the current upstream", r.stderr)

    def test_an_unknown_tag_fails(self):
        r = self.sync("v9.9.9")
        self.assertEqual(r.returncode, 2)
        self.assertIn("v9.9.9", r.stderr)


class DryRun(Repos):
    def test_reports_the_outcome_and_leaves_everything_as_it_was(self):
        self.upstream_release("v1.1.0", main_go="package main // v1.1\n")
        head = git(self.fork, "rev-parse", "HEAD")
        worktrees = git(self.fork, "worktree", "list")
        r = self.sync("--dry-run", "v1.1.0")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("merges cleanly", r.stdout)
        self.assertIn("upstream/chisel/main.go", r.stdout)
        self.assertEqual(git(self.fork, "rev-parse", "HEAD"), head)
        self.assertEqual(git(self.fork, "worktree", "list"), worktrees)
        self.assertEqual(git(self.fork, "status", "--porcelain"), "")

    def test_reports_conflicts_without_leaving_a_merge(self):
        self.upstream_release("v1.1.0", readme="chisel, new docs\n")
        r = self.sync("--dry-run", "v1.1.0")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("README.md", r.stdout)
        self.assertFalse((self.fork / ".git" / "MERGE_HEAD").exists())

    def test_allowed_on_main(self):
        self.upstream_release("v1.1.0", main_go="package main // v1.1\n")
        git(self.fork, "switch", "-q", "main")
        self.assertEqual(self.sync("--dry-run", "v1.1.0").returncode, 0)


class Check(Repos):
    def test_reports_a_newer_stable_release(self):
        self.upstream_release("v1.1.0", main_go="package main // v1.1\n")
        self.upstream_release("v1.2.0-rc1", main_go="package main // rc\n")
        r = self.sync("--check")
        self.assertEqual(r.returncode, 3, r.stdout + r.stderr)
        self.assertEqual(r.stdout.strip(), "new upstream release: v1.1.0 (current v1.0.0)")

    def test_up_to_date(self):
        r = self.sync("--check")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(r.stdout.strip(), "up to date: v1.0.0")


class WatchWorkflow(unittest.TestCase):
    """.github/workflows/nightly.yml's `watch` job: weekly, opens an issue for a new release, never more."""

    def setUp(self):
        path = WORKFLOWS / "nightly.yml"
        self.assertTrue(path.exists(), "no .github/workflows/nightly.yml")
        self.whole = path.read_text()
        self.text = "\n  watch:\n" + self.whole.split("\n  watch:\n")[1].split("\n  vpn-bench:\n")[0]

    def test_runs_weekly_and_by_hand_in_this_repository(self):
        self.assertRegex(self.whole, r"schedule:\n(\s+- cron: .+\n)+")
        self.assertIn("workflow_dispatch:", self.whole)
        self.assertIn("github.event.schedule == '41 4 * * 2'", self.text)
        self.assertIn("github.repository == 'JLCodeSource/chisel-rs'", self.text)

    def test_can_only_read_code_and_write_issues(self):
        perms = set(re.findall(r"^\s+(contents|issues|pull-requests|actions|packages): (\w+)$",
                               self.text, re.M))
        self.assertEqual(perms, {("contents", "read"), ("issues", "write")})
        # And nothing else in the workflow may write: the top level is read-only.
        self.assertRegex(self.whole, r"(?m)^permissions:\n  contents: read\n")

    def test_checks_and_opens_one_issue_per_release(self):
        self.assertIn("scripts/upstream-sync --check", self.text)
        self.assertIn("gh issue create", self.text)
        self.assertIn("gh issue list", self.text, "looks for an open issue first")
        self.assertIn("docs/upstream-sync.md", self.text)

    def test_never_merges_pushes_or_opens_a_pr(self):
        for forbidden in ("git push", "gh pr", "git merge", "upstream-sync v", "--dry-run"):
            self.assertNotIn(forbidden, self.text)


if __name__ == "__main__":
    unittest.main()
