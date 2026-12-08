"""Guard: the workflow files are consolidated, and no required check moved (crs-n0pf).

The maintainer wants about seven workflows instead of ~21. A job's check name is its `name:`
whatever file it is in, so merging files keeps the dev and main rulesets matching as long as
every required name still exists exactly once. This test pins both: the merged files exist
and their old files are gone, and every required check (docs/orchestration.md "Branch
protection", the two rulesets) is still the name of one job.
"""

import re
import unittest

from workflow_jobs import WORKFLOWS, all_workflows, jobs, top, workflow

# The contexts the `dev` and `main` rulesets require, exactly as written there.
REQUIRED_CHECKS = (
    "Commit messages and red/green order",
    "scripts/ unit tests",
    "Spelling",
    "Analyze (${{ matrix.language }})",  # CodeQL: expands to Analyze (actions|go|python|rust)
    "CI gate",
    "Conformance gate",
    "Crates gate",
    "Fuzz gate",
    "Rust gate",
    "Semver gate",
)

# step -> (the merged file, the files it replaced)
MERGED = {
    "nightly.yml": (
        "yanked-check.yml",
        "conformance-slow.yml",
        "upstream-watch.yml",
        "sanitizers.yml",
        "vpn-bench.yml",
        # slice 2: the fuzz long run (its PR replay and gate are in rust.yml) and the KEX cost
        "fuzz.yml",
        "kex-cost.yml",
    ),
    "rust.yml": ("ci.yml", "semver.yml", "tun-helper.yml"),
    "conformance.yml": ("conformance-platforms.yml", "e2e.yml"),
    "checks.yml": ("commit-lint.yml", "spelling.yml", "secrets.yml", "deny.yml",
                   # slice 3
                   "codeql.yml", "govulncheck.yml"),
}

# Where a required check's job now lives (the gates of the merged Rust workflow).
LIVES_IN = {
    "CI gate": "rust.yml",
    "Semver gate": "rust.yml",
    "Crates gate": "rust.yml",
    "Fuzz gate": "rust.yml",
    "E2E gate": "conformance.yml",
    "Govulncheck gate": "checks.yml",
    "Rust gate": "rust.yml",
}

# This count only goes down: checks, rust, conformance, nightly, release, crates and bench. Release
# and crates keep the publish safety (tag gates, the crates-io environment) in files of their own.
# Bench stays apart because it starts on a v* tag: zizmor flags every cache in a workflow a tag
# starts (cache-poisoning), so folding it into nightly.yml put nine findings on nightly's caches.
MAX_WORKFLOWS = 7


def job_names():
    names = []
    for path in all_workflows():
        for body in jobs(path.read_text()).values():
            m = re.search(r"(?m)^    name: (.+)$", body)
            if m:
                names.append(m.group(1).strip().strip("\"'"))
    return names


class WorkflowLayout(unittest.TestCase):
    def test_merged_files_exist_and_the_files_they_replaced_are_gone(self):
        for new, old in MERGED.items():
            self.assertTrue((WORKFLOWS / new).exists(), f"{new} is missing")
            for name in old:
                self.assertFalse((WORKFLOWS / name).exists(), f"{name} should be merged into {new}")

    def test_every_required_check_is_still_the_name_of_exactly_one_job(self):
        names = job_names()
        for check in REQUIRED_CHECKS:
            self.assertEqual(names.count(check), 1, f"{check!r}: {names.count(check)} jobs")

    def test_the_gates_of_the_merged_rust_workflow_are_in_it(self):
        for check, name in LIVES_IN.items():
            names = [m for body in jobs(workflow(name)).values() for m in re.findall(r"(?m)^    name: (.+)$", body)]
            self.assertIn(check, names, f"{check!r} is not in {name}")

    def test_crates_yml_keeps_only_the_publish_job(self):
        self.assertEqual(list(jobs(workflow("crates.yml"))), ["publish"])

    def test_the_nightly_workflow_runs_the_fuzz_long_run_and_the_kex_cost(self):
        text = workflow("nightly.yml")
        for job_id, which in (("fuzz-long", "fuzz"), ("kex-cost", "kex-cost")):
            self.assertIn(f"inputs.job == '{which}'", jobs(text)[job_id])

    def test_the_bench_record_job_alone_may_write_and_codeql_alone_writes_security_events(self):
        nightly, bench, checks = workflow("nightly.yml"), workflow("bench.yml"), workflow("checks.yml")
        for text in (nightly, bench, checks):
            self.assertRegex(top(text), r"(?m)^permissions:\n  contents: read$")
            self.assertNotIn("write", top(text).split("permissions:")[1].split("concurrency:")[0])
        self.assertIn("contents: write", jobs(bench)["record"])
        self.assertEqual(len(re.findall(r"(?m)^\s+contents: write", bench)), 1)
        self.assertNotIn("contents: write", nightly)
        self.assertIn("security-events: write", jobs(checks)["analyze"])
        self.assertEqual(len(re.findall(r"(?m)^\s+security-events: write", checks)), 1)

    def test_the_workflow_count_only_goes_down(self):
        self.assertLessEqual(len(all_workflows()), MAX_WORKFLOWS)

    def test_the_nightly_workflow_gives_each_schedule_its_own_concurrency_group(self):
        text = workflow("nightly.yml")
        self.assertIn("github.event.schedule", text.split("\njobs:\n")[0])
