"""Guards for AGENTS.md, the one set of instructions every agent works from (crs-exl0).

Two rules were learned the hard way and must not be dropped from it: the checks CI runs over the
README status block and the behaviour catalogue are part of the pre-push list, and new behaviour
rows take numbers from one place, so open PRs do not take the same ones.
"""

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
AGENTS = ROOT / "AGENTS.md"

# CI runs both over every push (commit-lint.yml, the scripts-tests job); each needs `--check`.
PUSH_CHECKS = [
    "python3 scripts/readme-status --check",
    "scripts/behaviour-check --check",
]


def push_rules(text):
    """The bullets that say what to run before every push."""
    return [
        line
        for line in text.splitlines()
        if re.match(r"- (Also )?before every push", line, re.IGNORECASE)
    ]


class AgentsMd(unittest.TestCase):
    def setUp(self):
        self.text = AGENTS.read_text()

    def test_there_is_a_pre_push_list(self):
        self.assertTrue(push_rules(self.text))

    def test_the_pre_push_list_names_the_status_and_behaviour_checks(self):
        listed = "\n".join(push_rules(self.text))
        for check in PUSH_CHECKS:
            with self.subTest(check=check):
                self.assertIn(f"`{check}`", listed)

    def test_behaviour_row_numbers_come_from_the_orchestrator(self):
        rule = [
            line
            for line in self.text.splitlines()
            if "behaviour" in line and "B-" in line and "orchestrator" in line
        ]
        self.assertTrue(rule, "AGENTS.md does not say who hands out behaviour-row numbers")
        self.assertRegex(" ".join(rule), r"renumber")


if __name__ == "__main__":
    unittest.main()
