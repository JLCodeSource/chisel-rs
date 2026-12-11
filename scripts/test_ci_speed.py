"""Guard: what keeps a pull request's CI short without losing coverage (crs-cywa)."""

import re
import unittest

from workflow_jobs import top, workflow

# The workflows a pull request runs.
PR_WORKFLOWS = ("checks.yml", "conformance.yml", "rust.yml")


def concurrency(name):
    """(group, cancel-in-progress) of a workflow's `concurrency:`, as written."""
    head = top(workflow(name))
    block = head[head.index("\nconcurrency:\n") :]
    return tuple(re.search(rf"(?m)^  {key}: (.+)$", block).group(1)
                 for key in ("group", "cancel-in-progress"))


class Concurrency(unittest.TestCase):
    def test_a_pull_request_replaces_its_older_run(self):
        for name in PR_WORKFLOWS:
            with self.subTest(workflow=name):
                group, cancel = concurrency(name)
                self.assertIn("github.ref", group)
                self.assertIn("github.event_name == 'pull_request'", cancel)

    def test_a_push_to_dev_or_main_never_shares_a_group(self):
        """GitHub cancels a *pending* run when a newer one joins its group, whatever
        `cancel-in-progress` says, so only a group of its own keeps a dev or main run."""
        for name in PR_WORKFLOWS:
            with self.subTest(workflow=name):
                self.assertIn("github.run_id", concurrency(name)[0])


if __name__ == "__main__":
    unittest.main()
