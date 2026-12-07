"""Guard: the container e2e suite (e2e/, docs/e2e-containers.md) runs in CI and locally.

Bead crs-9hr6.1: a workflow that starts on every pull request (so its gate can be required,
crs-rgax), runs nightly and by hand, uploads the containers' logs when it fails, and runs the
scenarios and the flat-network check that make targets define.
"""

import unittest
from pathlib import Path

from workflow_jobs import condition, job, needs

ROOT = Path(__file__).resolve().parent.parent
WORKFLOW = (ROOT / ".github" / "workflows" / "conformance.yml").read_text()


class E2eWorkflow(unittest.TestCase):
    def test_it_runs_on_pull_requests_pushes_nightly_and_by_hand(self):
        head = WORKFLOW.split("jobs:")[0]
        for trigger in ("pull_request:", "push:", "schedule:", "workflow_dispatch:"):
            self.assertIn(trigger, head)

    def test_the_gate_always_runs_over_the_path_filter_and_the_scenarios(self):
        gate = job(WORKFLOW, "e2e-gate")
        self.assertEqual(sorted(needs(gate)), ["e2e-changes", "topology"])
        self.assertEqual(condition(gate), "always()")
        self.assertIn("ci-gate verdict", gate)
        changes = job(WORKFLOW, "e2e-changes")
        self.assertIn("ci-gate changes", changes)
        # The nightly cron is its own; a push is filtered from `before` (crs-n0pf).
        self.assertIn("github.event.schedule == '17 3 * * *'", changes)
        self.assertIn("BEFORE: ${{ github.event.before }}", changes)

    def test_the_scenarios_run_through_make_with_the_flat_check_and_upload_logs(self):
        topology = job(WORKFLOW, "topology")
        self.assertEqual(needs(topology), ["e2e-changes"])
        self.assertIn("run: make e2e\n", topology)
        self.assertIn("run: make e2e-flat\n", topology)
        self.assertIn("upload-artifact", topology)
        self.assertIn("if: failure()", topology)
        self.assertIn("E2E_LOGS", topology)


class MakeTargets(unittest.TestCase):
    def test_the_targets_exist(self):
        makefile = (ROOT / "Makefile").read_text()
        for target in ("e2e-build:", "e2e:", "e2e-flat:"):
            self.assertIn("\n" + target, makefile)


class Topology(unittest.TestCase):
    def test_there_are_at_least_three_networks_and_the_domain_is_not_written_down(self):
        compose = (ROOT / "e2e" / "compose.yaml").read_text()
        networks = compose.split("\nnetworks:\n")[-1]
        self.assertGreaterEqual(len([l for l in networks.splitlines() if l.startswith("  ")]), 3)
        self.assertIn("${E2E_DOMAIN:?", compose)
        self.assertNotIn("example.org", compose)


if __name__ == "__main__":
    unittest.main()
