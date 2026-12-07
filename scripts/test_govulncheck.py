"""Guards for the govulncheck gate on conformance/ (bead pf-3c2).

conformance/ is our own Go module: CI scans it with scripts/govulncheck-conformance and fails
on any finding. upstream/chisel (the Go reference implementation) only moves with an upstream
merge, so it is not gated; its known findings are recorded in UPSTREAM.md.
"""

import re
import unittest

from workflow_jobs import ROOT, WORKFLOWS, all_workflows, condition, job, needs
from workflow_steps import steps

SCRIPT = ROOT / "scripts" / "govulncheck-conformance"
LIB = ROOT / "scripts" / "govulncheck-lib"
CONFORMANCE_CI = WORKFLOWS / "conformance.yml"


class Script(unittest.TestCase):
    def setUp(self):
        self.text = SCRIPT.read_text()

    def test_is_executable(self):
        self.assertTrue(SCRIPT.stat().st_mode & 0o111)

    def test_pins_the_govulncheck_version_in_the_shared_lib(self):
        self.assertIn('source "$(dirname "${BASH_SOURCE[0]}")/govulncheck-lib"', self.text)
        self.assertIn("install_govulncheck", self.text)
        self.assertRegex(LIB.read_text(), r"GOVULNCHECK_VERSION=v\d+\.\d+\.\d+\n")
        self.assertIn("govulncheck@$GOVULNCHECK_VERSION", LIB.read_text())

    def test_scans_commands_and_test_binaries_of_conformance(self):
        self.assertIn('cd "$root/conformance"', self.text)
        self.assertIn("go build -o", self.text)
        self.assertIn("./cmd/...", self.text)
        self.assertIn("go test -c -o", self.text)
        self.assertIn("TestGoFiles", self.text)
        self.assertIn("-mode binary", self.text)

    def test_a_finding_fails_the_run(self):
        self.assertIn("set -euo pipefail", self.text)
        self.assertRegex(self.text, r"\|\| status=1")
        self.assertIn('exit "$status"', self.text)


class Ci(unittest.TestCase):
    def test_the_conformance_unit_job_runs_the_gate_on_the_latest_go(self):
        # The unit job: from its key up to the next job key, whichever job comes next.
        unit = job(CONFORMANCE_CI.read_text(), "unit")
        self.assertIn("run: scripts/govulncheck-conformance", unit)
        self.assertRegex(unit, r"go-version: stable\n\s+check-latest: true")

    def test_every_setup_go_takes_the_latest_patch_release(self):
        """Without check-latest, setup-go may use the runner's cached Go, an older patch release
        without the latest stdlib security fixes."""
        missing, seen = [], 0
        for wf in all_workflows():
            for step in steps(wf.read_text()):
                if "uses: actions/setup-go@" not in step:
                    continue
                seen += 1
                if "check-latest: true" not in step:
                    missing.append(wf.name)
        self.assertGreater(seen, 0, "no setup-go step found: the guard would pass vacuously")
        self.assertEqual(missing, [])


class ConformanceToolchain(unittest.TestCase):
    def test_conformance_builds_with_a_fixed_toolchain(self):
        """go1.27.4 carries the stdlib fixes govulncheck asks for (GO-2026-6859 and earlier)."""
        gomod = (ROOT / "conformance" / "go.mod").read_text()
        toolchain = re.search(r"^toolchain go(\d+)\.(\d+)\.(\d+)$", gomod, re.M)
        self.assertIsNotNone(toolchain, "conformance/go.mod has no toolchain line")
        self.assertGreaterEqual(tuple(map(int, toolchain.groups())), (1, 27, 4))


UPSTREAM_SCRIPT = ROOT / "scripts" / "govulncheck-upstream"
WORKFLOW = WORKFLOWS / "checks.yml"


class UpstreamScript(unittest.TestCase):
    """upstream/chisel is the reference binary we build: it is scanned, and only reported (bead
    crs-wwxa.2): its findings go to crs-9ax (raised upstream, or taken at the next sync)."""

    def setUp(self):
        self.text = UPSTREAM_SCRIPT.read_text()

    def test_is_executable(self):
        self.assertTrue(UPSTREAM_SCRIPT.stat().st_mode & 0o111)

    def test_scans_the_built_binary_with_the_pinned_version(self):
        self.assertIn("govulncheck-lib", self.text)
        self.assertIn("install_govulncheck", self.text)
        self.assertIn('cd "$root/upstream/chisel"', self.text)
        self.assertIn("go build -o", self.text)
        self.assertIn("-mode binary", self.text)

    def test_a_finding_is_reported_not_failed(self):
        self.assertIn("|| true", self.text)
        self.assertIn("GITHUB_STEP_SUMMARY", self.text)
        self.assertIn("crs-9ax", self.text)


class Workflow(unittest.TestCase):
    """The govulncheck workflow: on pull requests that touch Go, weekly and by hand, with an
    always-running gate over the path filter and conformance only (crs-rgax)."""

    def setUp(self):
        self.text = WORKFLOW.read_text()

    def test_it_runs_on_pull_requests_pushes_weekly_and_by_hand(self):
        head = self.text.split("jobs:")[0]
        for trigger in ("pull_request:", "push:", "schedule:", "workflow_dispatch:"):
            self.assertIn(trigger, head)
        # Its own cron and path filter are in its jobs now (crs-n0pf); a push is filtered from `before`.
        changes = job(self.text, "govulncheck-changes")
        self.assertIn("github.event.schedule == '41 4 * * 1'", changes)
        self.assertIn("**/*.go", changes)
        self.assertIn("go.sum", changes)
        self.assertIn("BEFORE: ${{ github.event.before }}", changes)

    def test_conformance_is_gated_and_upstream_is_report_only(self):
        self.assertIn("run: scripts/govulncheck-conformance", job(self.text, "govulncheck-conformance"))
        upstream = job(self.text, "govulncheck-upstream")
        self.assertIn("run: scripts/govulncheck-upstream", upstream)
        self.assertIn("continue-on-error: true", upstream)

    def test_the_gate_always_runs_and_waits_for_conformance_not_upstream(self):
        gate = job(self.text, "govulncheck-gate")
        self.assertEqual(sorted(needs(gate)), ["govulncheck-changes", "govulncheck-conformance"])
        self.assertEqual(condition(gate), "always()")
        self.assertIn("ci-gate verdict", gate)
        self.assertIn("ci-gate changes", job(self.text, "govulncheck-changes"))

    def test_it_runs_in_the_merge_queue(self):
        self.assertRegex(self.text, r"(?m)^  merge_group:")

    def test_every_action_is_pinned_by_commit_sha(self):
        for line in re.findall(r"uses: (\S+)", self.text):
            self.assertRegex(line, r"@[0-9a-f]{40}$", line)

    def test_go_is_the_latest_patch_release(self):
        self.assertIn("check-latest: true", self.text)


if __name__ == "__main__":
    unittest.main()
