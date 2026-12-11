"""Guard: what keeps a pull request's CI short without losing coverage (crs-cywa)."""

import unittest

from workflow_jobs import ROOT, concurrency, gate_problems, job, workflow

# The workflows a pull request runs.
PR_WORKFLOWS = ("checks.yml", "conformance.yml", "rust.yml")


class Concurrency(unittest.TestCase):
    def test_a_pull_request_replaces_its_older_run(self):
        for name in PR_WORKFLOWS:
            with self.subTest(workflow=name):
                block = concurrency(workflow(name))
                self.assertIn("github.ref", block["group"])
                self.assertIn("github.event_name == 'pull_request'", block["cancel-in-progress"])

    def test_a_push_to_dev_or_main_never_shares_a_group(self):
        """GitHub cancels a *pending* run when a newer one joins its group, whatever
        `cancel-in-progress` says, so only a group of its own keeps a dev or main run."""
        for name in PR_WORKFLOWS:
            with self.subTest(workflow=name):
                self.assertIn("github.run_id", concurrency(workflow(name))["group"])

# (workflow, the one check a ruleset needs from it, the required checks' jobs it stands for).
# Conformance already has one: "Conformance gate" (test_ci_gate.py).
AGGREGATES = (
    ("checks.yml", "Checks required", ["commit-lint", "scripts-tests", "codespell", "analyze",
                                       "deny-gate"]),
    ("rust.yml", "Rust required", ["gate", "ci-gate", "semver-gate", "crates-gate", "fuzz-gate"]),
)


class OneRequiredCheckPerWorkflow(unittest.TestCase):
    def test_each_workflow_ends_in_one_gate_over_its_required_jobs(self):
        for name, _, needed in AGGREGATES:
            with self.subTest(workflow=name):
                self.assertEqual(gate_problems(workflow(name), needed, "required"), [])

    def test_only_a_pull_request_or_merge_group_reports_the_required_name(self):
        """A push run of the same commit skips jobs a pull request runs, so its pass must not
        count as the required check's."""
        for name, check, _ in AGGREGATES:
            with self.subTest(workflow=name):
                body = job(workflow(name), "required") or ""
                self.assertIn(
                    "name: ${{ (github.event_name == 'pull_request' || github.event_name == "
                    f"'merge_group') && '{check}' || ", body)

    def test_the_branch_protection_change_is_written_down(self):
        docs = (ROOT / "docs" / "orchestration.md").read_text()
        for _, check, _ in AGGREGATES:
            self.assertIn(f"`{check}`", docs)


if __name__ == "__main__":
    unittest.main()
