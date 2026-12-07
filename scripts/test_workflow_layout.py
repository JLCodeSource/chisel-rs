"""Guard: the workflow files are consolidated, and no required check moved (crs-n0pf).

The maintainer wants about seven workflows instead of ~21. A job's check name is its `name:`
whatever file it is in, so merging files keeps the dev and main rulesets matching as long as
every required name still exists exactly once. This test pins both: the merged files exist
and their old files are gone, and every required check (docs/orchestration.md "Branch
protection", the two rulesets) is still the name of one job.
"""

import re
import unittest

from workflow_jobs import WORKFLOWS, all_workflows, jobs, workflow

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
    ),
    "checks.yml": ("commit-lint.yml", "spelling.yml", "secrets.yml", "deny.yml"),
}

# The files still to merge are a ratchet: this count only goes down, to about seven.
MAX_WORKFLOWS = 16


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

    def test_the_workflow_count_only_goes_down(self):
        self.assertLessEqual(len(all_workflows()), MAX_WORKFLOWS)

    def test_the_nightly_workflow_gives_each_schedule_its_own_concurrency_group(self):
        text = workflow("nightly.yml")
        self.assertIn("github.event.schedule", text.split("\njobs:\n")[0])
