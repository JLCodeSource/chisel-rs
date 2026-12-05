"""Guard: CI runs `cargo semver-checks` on the `chisel-rs` library API (decision 0004 section 6, crs-246).

- only `chisel-rs` is checked: it is the one crate with a stable API. The internal crates
  (`chisel-rs-core`, `-tunnel`, `-client`, `-server`, `-russh`) promise nothing and are pinned
  exactly, so checking them would only produce noise;
- the baseline is the last `chisel-rs` release on crates.io (cargo-semver-checks' default), so
  within 0.2.x a breaking change fails until the version says 0.3;
- the tool version is pinned, so a new lint release cannot fail an unrelated pull request;
- it runs on pull requests to `dev` and `main` and on pushes to them, when Rust code or
  manifests change;
- docs/publishing.md says so.
"""

import re
import unittest
from pathlib import Path

from workflow_jobs import job, top

ROOT = Path(__file__).resolve().parent.parent
WORKFLOW = ROOT / ".github" / "workflows" / "semver.yml"
PATHS = '["crates/**", "vendor/**", "Cargo.toml", "Cargo.lock", ".github/workflows/semver.yml"]'


def workflow():
    return WORKFLOW.read_text()


class SemverChecks(unittest.TestCase):
    def test_runs_on_pull_requests_and_pushes_to_dev_and_main(self):
        triggers = top(workflow())
        for event in ("pull_request", "push"):
            with self.subTest(event=event):
                self.assertIn(f"  {event}:\n    branches: [main, dev]\n    paths: {PATHS}\n", triggers)

    def test_pins_the_cargo_semver_checks_version(self):
        self.assertRegex(job(workflow(), "semver-checks"), r"tool: cargo-semver-checks@\d+\.\d+\.\d+\n")

    def test_checks_only_chisel_rs_against_its_crates_io_release(self):
        text = job(workflow(), "semver-checks")
        runs = re.findall(r"(?m)^\s+(?:- )?run: (cargo semver-checks.*)$", text)
        self.assertEqual(runs, ["cargo semver-checks --package chisel-rs"])
        for forbidden in ("--workspace", "--baseline-rev", "--baseline-root", "--baseline-version"):
            with self.subTest(flag=forbidden):
                self.assertNotIn(forbidden, text)

    def test_publishing_docs_describe_the_check(self):
        docs = (ROOT / "docs" / "publishing.md").read_text()
        self.assertIn("cargo semver-checks --package chisel-rs", docs)
        self.assertIn(".github/workflows/semver.yml", docs)


if __name__ == "__main__":
    unittest.main()
