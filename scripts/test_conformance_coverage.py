"""The Go coverage report stays off the conformance gate's path (bead pf-wrt).

`make coverage` builds an instrumented Go chisel and runs the whole suite against it, which
added a minute or more to the ratchet job, the check every PR waits on. It needs nothing that
job produces, so it runs as its own job that starts with the others, and the gate never waits
for it. The `go-coverage` artifact is still uploaded.
"""

import re
import unittest
from pathlib import Path

from workflow_jobs import job, jobs

ROOT = Path(__file__).resolve().parent.parent
CONFORMANCE_CI = ROOT / ".github" / "workflows" / "conformance.yml"


def needs(job_text):
    """The job ids a job's `needs:` names (a single id or a [list]); empty without one."""
    m = re.search(r"(?m)^    needs: (\[[^\]]*\]|[\w-]+)$", job_text)
    if not m:
        return []
    return [n.strip() for n in m.group(1).strip("[]").split(",") if n.strip()]


class CoverageJob(unittest.TestCase):
    def setUp(self):
        self.text = CONFORMANCE_CI.read_text()

    def test_the_gate_does_not_run_coverage(self):
        ratchet = job(self.text, "ratchet")
        self.assertIsNotNone(ratchet)
        self.assertNotIn("make coverage", ratchet)
        self.assertNotIn("go-coverage", ratchet)

    def test_a_coverage_job_runs_the_report_and_uploads_it(self):
        coverage = job(self.text, "coverage")
        self.assertIsNotNone(coverage, "no `coverage` job in conformance.yml")
        self.assertIn("run: make coverage", coverage)
        upload = coverage[coverage.index("run: make coverage") :]
        self.assertIn("uses: actions/upload-artifact@", upload)
        self.assertIn("name: go-coverage", upload)
        self.assertIn("path: conformance/coverage/", upload)
        # A failed suite still leaves a useful partial report.
        self.assertIn("if: always()", upload)

    def test_only_the_coverage_job_runs_coverage(self):
        running = [name for name, text in jobs(self.text).items() if "make coverage" in text]
        self.assertEqual(running, ["coverage"])

    def test_coverage_waits_for_nothing_and_nothing_waits_for_it(self):
        all_jobs = jobs(self.text)
        self.assertEqual(needs(all_jobs["coverage"]), [], "coverage should start at once")
        for name, text in all_jobs.items():
            self.assertNotIn("coverage", needs(text), f"{name} waits for coverage")


class Needs(unittest.TestCase):
    def test_reads_a_single_id_a_list_or_none(self):
        self.assertEqual(needs("  a:\n    needs: build\n"), ["build"])
        self.assertEqual(needs("  a:\n    needs: [build, unit]\n"), ["build", "unit"])
        self.assertEqual(needs("  a:\n    runs-on: x\n"), [])


if __name__ == "__main__":
    unittest.main()
