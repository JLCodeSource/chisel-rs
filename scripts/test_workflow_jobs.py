"""Tests for scripts/workflow_jobs.py, the workflow slicing the CI tests share."""

import unittest

from workflow_jobs import condition, gate_problems, job, jobs, needs

WORKFLOW = """name: x
on: push
jobs:
  build:
    runs-on: ubuntu-latest
  test:
    needs: build
    runs-on: ubuntu-latest
  gate:
    needs: [build, test]
    runs-on: ubuntu-latest
"""


class Slicing(unittest.TestCase):
    def test_jobs_are_keyed_by_id(self):
        self.assertEqual(list(jobs(WORKFLOW)), ["build", "test", "gate"])
        self.assertIsNone(job(WORKFLOW, "missing"))

    def test_needs_reads_one_id_a_list_or_none(self):
        self.assertEqual(needs(job(WORKFLOW, "build")), [])
        self.assertEqual(needs(job(WORKFLOW, "test")), ["build"])
        self.assertEqual(needs(job(WORKFLOW, "gate")), ["build", "test"])

    def test_needs_ignores_a_needs_word_elsewhere(self):
        self.assertEqual(needs("  a:\n    # needs: build\n    run: echo needs: x\n"), [])

    def test_condition_reads_the_job_if_not_a_step_if(self):
        text = "  a:\n    if: always()\n    steps:\n      - if: failure()\n"
        self.assertEqual(condition(text), "always()")
        self.assertEqual(condition("  a:\n    steps:\n      - if: failure()\n"), "")


class Gate(unittest.TestCase):
    GATE = WORKFLOW + "    if: always()\n    steps:\n      - run: python3 scripts/ci-gate verdict\n"

    def test_a_right_gate_has_no_problems(self):
        self.assertEqual(gate_problems(self.GATE, ["build", "test"]), [])

    def test_each_wrong_part_is_named(self):
        self.assertEqual(gate_problems(WORKFLOW, ["build"], name="missing"), ["no `missing` job"])
        problems = gate_problems(WORKFLOW, ["build"])
        self.assertEqual(len(problems), 3, problems)


if __name__ == "__main__":
    unittest.main()
