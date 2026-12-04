"""Tests for scripts/workflow_jobs.py, the workflow slicing the CI tests share."""

import unittest

from workflow_jobs import job, jobs, needs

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


if __name__ == "__main__":
    unittest.main()
