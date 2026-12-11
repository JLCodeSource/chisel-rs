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
# What a worker or an unattended orchestrator is told besides AGENTS.md.
PROMPTS = ["docs/worker-prompt.md", "docs/autonomous-prompt.md", "docs/orchestration.md"]

# CI runs both over every push (checks.yml, the scripts-tests job); each needs `--check`.
PUSH_CHECKS = [
    "python3 scripts/readme-status --check",
    "scripts/behaviour-check --check",
]


def bullet(text, phrase):
    """The whole bullet (with its wrapped continuation lines) whose first line holds `phrase`."""
    lines = text.splitlines()
    for i, line in enumerate(lines):
        if line.startswith("- ") and phrase in line.lower():
            block = [line]
            for more in lines[i + 1 :]:
                if not more.startswith("  "):
                    break
                block.append(more)
            return " ".join(part.strip() for part in block)
    return ""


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

    def test_the_pre_push_list_goes_by_the_risk_tier(self):
        """crs-7tgq: scripts/risk-tier says what to run; the ratchet runs once, and only at T3."""
        listed = "\n".join(push_rules(self.text))
        for needle in ("`scripts/risk-tier`", "ratchet once", "T3"):
            with self.subTest(needle=needle):
                self.assertIn(needle, listed)
        self.assertNotIn("`make ratchet` twice", self.text)

    def test_no_prompt_still_asks_for_the_ratchet_twice(self):
        for name in PROMPTS:
            with self.subTest(doc=name):
                text = (ROOT / name).read_text()
                self.assertNotRegex(text, r"make ratchet`? \(?twice")
                self.assertIn("scripts/risk-tier", text)

    def test_the_tier_is_reported_and_reviewed(self):
        """crs-7tgq: a PR body states its tier; the orchestrator checks it and may raise it."""
        self.assertRegex(self.text, r"(?i)body states the (risk )?tier")
        self.assertRegex(self.text, r"(?i)check the tier[^.]*raise it")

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

    def test_unattended_runs_reuse_a_worker_and_clear_it(self):
        """crs-yg7i: unattended, a finished worker takes its next bead in the same session and is
        cleared (not archived) after each bead; such workers start with Remote Control off."""
        said = bullet(self.text, "unattended runs").lower()
        self.assertTrue(said, "AGENTS.md does not say how unattended runs handle worker sessions")
        for needle in ("same session", "clear", "not archived", "remote control off"):
            with self.subTest(needle=needle):
                self.assertIn(needle, said)


if __name__ == "__main__":
    unittest.main()
