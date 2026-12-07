"""Guards for the sanitizer and Miri workflow (bead crs-wwxa.15).

the `asan` and `miri` jobs of `nightly.yml` (crs-n0pf) run on a schedule and on demand, not on pull requests:
- every fuzz target's corpus and saved findings are replayed under AddressSanitizer
  (`cargo fuzz run -s address`), one matrix entry per file in fuzz/fuzz_targets, so a new
  target is covered or this test fails;
- Miri runs the unit tests of the pure parsing modules, and docs/security/sanitizers.md says
  which modules, and which are left out and why.
Every action is pinned by full commit SHA with its version in a comment, and checkout does not
persist credentials (the same rule as test_workflow_security.py, kept here so it holds for this
workflow when run alone).
"""

import re
import unittest

from workflow_jobs import ROOT, WORKFLOWS, job, jobs, top

WORKFLOW = WORKFLOWS / "nightly.yml"
DOC = ROOT / "docs" / "security" / "sanitizers.md"
TARGETS = sorted(p.stem for p in (ROOT / "fuzz" / "fuzz_targets").glob("*.rs"))

# The unit-test filters Miri runs, per crate: pure parsing and policy code, no sockets or clock.
MIRI_FILTERS = {
    "chisel-rs-core": ["remote::", "config::", "identities::", "vpn::", "go_regex::", "users::"],
    "chisel-rs-tunnel": ["packets::", "icmp::", "udp::"],
}


class Workflow(unittest.TestCase):
    def setUp(self):
        self.text = WORKFLOW.read_text()

    def test_it_runs_nightly_and_on_demand_not_on_pull_requests(self):
        trigger = top(self.text)
        self.assertIn("schedule:", trigger)
        self.assertIn("workflow_dispatch:", trigger)
        for name in ("asan", "miri"):
            self.assertIn("github.event.schedule == '23 2 * * *'", job(self.text, name))
            self.assertIn("inputs.job == 'sanitizers'", job(self.text, name))
        self.assertNotIn("pull_request", trigger.replace("pull_requests", ""))

    def test_every_fuzz_target_is_replayed_under_asan(self):
        asan = job(self.text, "asan")
        match = re.search(r"target: \[([^\]]*)\]", asan)
        self.assertEqual(sorted(t.strip() for t in match.group(1).split(",")), TARGETS)
        self.assertIn("fuzz run -s address", asan)
        self.assertIn("-runs=0", asan)
        self.assertIn("fuzz/regressions/", asan)

    def test_miri_runs_each_listed_filter(self):
        miri = job(self.text, "miri")
        self.assertIn("components: miri", miri)
        for crate, filters in MIRI_FILTERS.items():
            line = next((l for l in miri.splitlines() if f"-p {crate}" in l), "")
            self.assertIn("cargo miri test", line, crate)
            for name in filters:
                with self.subTest(crate=crate, filter=name):
                    self.assertIn(name, line)

    def test_no_sanitizer_job_gates_a_pull_request(self):
        self.assertEqual(list(jobs(self.text)), ["asan", "miri", "slow", "yanked-check", "watch", "vpn-bench", "fuzz-long", "kex-cost", "bench", "record"])


class Pinning(unittest.TestCase):
    def setUp(self):
        self.text = WORKFLOW.read_text()

    def test_every_action_is_pinned_by_commit_sha_with_a_version_comment(self):
        uses = re.findall(r"(?m)^\s*-?\s*uses: (\S+)(.*)$", self.text)
        self.assertTrue(uses)
        for ref, rest in uses:
            with self.subTest(uses=ref):
                self.assertRegex(ref, r"@[0-9a-f]{40}$")
                self.assertRegex(rest, r"#\s*\S+")

    def test_checkout_does_not_persist_credentials(self):
        for name, text in jobs(self.text).items():
            if name == "record":
                continue  # pushes the bench-results branch with the checkout's token, on purpose
            with self.subTest(job=name):
                for block in re.split(r"(?m)^      - ", text)[1:]:
                    if "actions/checkout@" in block:
                        self.assertIn("persist-credentials: false", block)


class Docs(unittest.TestCase):
    def setUp(self):
        self.text = DOC.read_text()

    def test_it_names_what_runs_and_what_is_left_out_and_why(self):
        for needle in ("AddressSanitizer", "Miri", "nightly.yml", "fuzz/regressions", "Excluded"):
            with self.subTest(needle=needle):
                self.assertIn(needle, self.text)
        for crate, filters in MIRI_FILTERS.items():
            for name in filters:
                with self.subTest(filter=name):
                    self.assertIn(f"`{name}`", self.text)
        for target in TARGETS:
            with self.subTest(target=target):
                self.assertIn(f"`{target}`", self.text)
        for left_out in ("reset_tests", "isolation", "ssh", "tokio"):
            with self.subTest(left_out=left_out):
                self.assertIn(left_out, self.text)


if __name__ == "__main__":
    unittest.main()
