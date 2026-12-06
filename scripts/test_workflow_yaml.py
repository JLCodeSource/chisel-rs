"""Every workflow file parses as strict YAML (crs-mmqs). GitHub rejects a file it cannot
parse, so the workflow fails on every push without running a single job; a plain scalar
holding `x:: y` (a colon followed by a space) is the usual trap.
"""

import unittest

try:
    import yaml
except ImportError:  # PyYAML is not part of the standard library
    yaml = None

from workflow_jobs import WORKFLOWS


class WorkflowYaml(unittest.TestCase):
    @unittest.skipIf(yaml is None, "PyYAML is not installed")
    def test_every_workflow_parses(self):
        for path in sorted(WORKFLOWS.glob("*.yml")):
            with self.subTest(workflow=path.name):
                yaml.safe_load(path.read_text())


if __name__ == "__main__":
    unittest.main()
