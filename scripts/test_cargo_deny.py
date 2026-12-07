"""Guard: CI runs `cargo deny` over both cargo workspaces (bead crs-wwxa.1).

- `deny.toml` checks advisories (RustSec), bans, licences and sources:
  - licences: an allow-list of permissive licences only, consistent with the project's MIT;
  - sources: crates.io's index only (the vendored russh is a path dependency, which is not a
    source), and no git dependencies;
  - an advisory ignore carries a reason that names the bead that removes it;
- the `deny` job of `.github/workflows/checks.yml` runs it on pull requests and daily, on the root workspace and
  on `fuzz/` (its own workspace), with a pinned cargo-deny, behind an always-running gate
  (the crs-rgax pattern; scripts/test_ci_gate.py checks the gate's shape).
"""

import re
import tomllib
import unittest

from workflow_jobs import ROOT, WORKFLOWS, job, jobs, needs, top

WORKFLOW = WORKFLOWS / "checks.yml"
COPYLEFT = re.compile(r"GPL|MPL|EPL|CDDL|OSL|EUPL|SSPL")


def config():
    return tomllib.loads((ROOT / "deny.toml").read_text())


class DenyConfig(unittest.TestCase):
    def test_licences_allow_permissive_ones_only(self):
        allow = config()["licenses"]["allow"]
        self.assertIn("MIT", allow)
        self.assertIn("Apache-2.0", allow)
        for licence in allow:
            with self.subTest(licence=licence):
                self.assertNotRegex(licence, COPYLEFT)

    def test_sources_are_crates_io_only(self):
        sources = config()["sources"]
        self.assertEqual(sources["unknown-registry"], "deny")
        self.assertEqual(sources["unknown-git"], "deny")
        self.assertEqual(
            sources["allow-registry"], ["https://github.com/rust-lang/crates.io-index"]
        )
        self.assertEqual(sources.get("allow-git", []), [])

    def test_bans_look_at_duplicate_versions(self):
        self.assertIn(config()["bans"]["multiple-versions"], {"warn", "deny"})

    def test_every_advisory_ignore_has_a_reason_and_an_expiry_bead(self):
        for entry in config()["advisories"].get("ignore", []):
            with self.subTest(advisory=entry["id"]):
                self.assertRegex(entry["reason"], r"crs-[0-9a-z.]+")

    def test_features_and_targets_are_not_narrowed(self):
        self.assertTrue(config()["graph"]["all-features"])


class DenyWorkflow(unittest.TestCase):
    def setUp(self):
        self.text = WORKFLOW.read_text()

    def test_runs_on_pull_requests_and_daily(self):
        triggers = top(self.text)
        self.assertRegex(triggers, r"(?m)^  pull_request:")
        self.assertIn('    - cron: "17 6 * * *"', triggers)
        self.assertIn("github.event_name != 'push'", job(self.text, "deny-changes"))
        # Pull requests filter in a job (crs-rgax), so the trigger carries no paths.
        self.assertNotRegex(triggers, r"paths(-ignore)?:")

    def test_checks_both_workspaces_with_a_pinned_tool(self):
        self.assertRegex(self.text, r"tool: cargo-deny@\d+\.\d+\.\d+")
        body = job(self.text, "deny")
        self.assertIn("cargo deny --manifest-path Cargo.toml --workspace check", body)
        self.assertIn("cargo deny --manifest-path fuzz/Cargo.toml check", body)

    def test_the_filter_covers_manifests_locks_and_the_config(self):
        paths = re.search(r"PATHS: '(\[.+\])'", job(self.text, "deny-changes")).group(1)
        for needed in ("**/Cargo.toml", "**/Cargo.lock", "deny.toml", ".github/workflows/checks.yml"):
            self.assertIn(f'"{needed}"', paths)

    def test_has_a_filter_check_and_gate(self):
        self.assertEqual(needs(job(self.text, "deny")), ["deny-changes"])
        self.assertEqual(sorted(needs(job(self.text, "deny-gate"))), ["deny", "deny-changes"])


if __name__ == "__main__":
    unittest.main()
