"""Guards for AGENTS.md, the one set of instructions every agent works from (crs-exl0).

Three rules were learned the hard way and must not be dropped from it: the checks CI runs over the
README status block and the behaviour catalogue are part of the pre-push list; new behaviour rows
take numbers from one place, so open PRs do not take the same ones; and a worker session lives for
one bead (crs-yg7i).
"""

import re
import unittest

from workflow_jobs import ROOT

AGENTS = ROOT / "AGENTS.md"

# CI runs both over every push (checks.yml, the scripts-tests job); each needs `--check`.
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

    def test_a_worker_session_lives_for_one_bead(self):
        """crs-yg7i: a worker ends at the orchestrator's approval, after handing over new-bead
        suggestions, and the next bead gets a fresh session."""
        rule = [line for line in self.text.splitlines() if "one session per bead" in line.lower()]
        self.assertTrue(rule, "AGENTS.md does not say a worker session lives for one bead")
        said = " ".join(rule).lower()
        for needle in ("approv", "suggest", "archive", "new session", "second bead"):
            with self.subTest(needle=needle):
                self.assertIn(needle, said)


if __name__ == "__main__":
    unittest.main()
