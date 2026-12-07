"""The dev branch merges through GitHub's merge queue (crs-mergequeue): every workflow that
provides a required check must also run on `merge_group`, or the queue waits for a check that
never starts, and commit-lint must lint the merge group's own range.
"""

import re
import unittest

from workflow_jobs import top, workflow

# The workflows behind the dev ruleset's required checks (the gates, commit lint, the scripts
# tests, spelling and CodeQL's Analyze jobs), plus the cargo-deny, e2e and gitleaks gates.
REQUIRED = [
    "ci.yml",
    "codeql.yml",
    "commit-lint.yml",
    "conformance.yml",
    "crates.yml",
    "deny.yml",
    "e2e.yml",
    "fuzz.yml",
    "rust.yml",
    "secrets.yml",
    "semver.yml",
    "spelling.yml",
]

TRIGGER = re.compile(r"(?m)^  merge_group:")


class MergeQueue(unittest.TestCase):
    def test_required_workflows_run_on_merge_group(self):
        for name in REQUIRED:
            with self.subTest(workflow=name):
                text = workflow(name)
                self.assertRegex(top(text), TRIGGER, f"{name} has no merge_group trigger")

    def test_commit_lint_lints_the_merge_group_range(self):
        text = workflow("commit-lint.yml")
        self.assertIn("github.event.merge_group.base_sha", text)
        self.assertIn("github.event.merge_group.head_sha", text)


if __name__ == "__main__":
    unittest.main()
