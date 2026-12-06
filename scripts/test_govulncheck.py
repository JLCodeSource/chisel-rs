"""Guards for the govulncheck gate on conformance/ (bead pf-3c2).

conformance/ is our own Go module: CI scans it with scripts/govulncheck-conformance and fails
on any finding. upstream/chisel (the Go reference implementation) only moves with an upstream
merge, so it is not gated; its known findings are recorded in UPSTREAM.md.
"""

import re
import unittest
from pathlib import Path

from workflow_jobs import WORKFLOWS, job
from workflow_steps import steps

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "govulncheck-conformance"
CONFORMANCE_CI = WORKFLOWS / "conformance.yml"


class Script(unittest.TestCase):
    def setUp(self):
        self.text = SCRIPT.read_text()

    def test_is_executable(self):
        self.assertTrue(SCRIPT.stat().st_mode & 0o111)

    def test_pins_the_govulncheck_version(self):
        self.assertRegex(self.text, r"GOVULNCHECK_VERSION=v\d+\.\d+\.\d+\n")
        self.assertIn("govulncheck@$GOVULNCHECK_VERSION", self.text)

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
        for wf in sorted(WORKFLOWS.glob("*.yml")):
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


if __name__ == "__main__":
    unittest.main()
