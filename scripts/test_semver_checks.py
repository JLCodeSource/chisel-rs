"""Guard: CI runs `cargo semver-checks` on the `chisel-rs` library API (decision 0004 section 6, crs-246).

- `chisel-rs` is the one crate with a stable API, but nearly all of it is re-exported
  (`chisel_rs::server::Server` is `chisel_server::Server`). cargo-semver-checks reads rustdoc
  JSON, which describes only a crate's own items, so a method removed from a re-exported type
  passes a check of `chisel-rs` alone. The crates whose types `chisel_rs` re-exports are
  therefore checked too. They still have no stable API of their own; an item the check flags
  that is not part of the `chisel_rs` API is made `#[doc(hidden)]` or `pub(crate)`;
- `chisel-rs-tunnel` and the russh fork are not checked: nothing of theirs is re-exported;
- the baseline is each crate's last release on crates.io (cargo-semver-checks' default), so
  within 0.2.x a breaking change fails until the version says 0.3;
- the tool version is pinned, so a new lint release cannot fail an unrelated pull request;
- it runs on pull requests to `dev` and `main` and on pushes to them, when Rust code or
  manifests change;
- docs/publishing.md gives the same command and says why the internal crates are in it.
"""

import re
import unittest
from pathlib import Path

from workflow_jobs import WORKFLOWS, job, top

ROOT = Path(__file__).resolve().parent.parent
WORKFLOW = WORKFLOWS / "semver.yml"
PATHS = '["crates/**", "vendor/**", "Cargo.toml", "Cargo.lock", ".github/workflows/semver.yml"]'
# chisel-rs and the crates whose types it re-exports (crates/cli/src/lib.rs).
CHECKED = ["chisel-rs", "chisel-rs-server", "chisel-rs-client"]


def workflow():
    return WORKFLOW.read_text()


def commands():
    """The `cargo semver-checks` command lines the job runs."""
    return re.findall(r"(?m)^\s+(?:- )?run: (cargo semver-checks.*)$", job(workflow(), "semver-checks"))


class SemverChecks(unittest.TestCase):
    def test_runs_on_pull_requests_and_pushes_to_dev_and_main(self):
        triggers = top(workflow())
        for event in ("pull_request", "push"):
            with self.subTest(event=event):
                self.assertIn(f"  {event}:\n    branches: [main, dev]\n    paths: {PATHS}\n", triggers)

    def test_pins_the_cargo_semver_checks_version(self):
        self.assertRegex(job(workflow(), "semver-checks"), r"tool: cargo-semver-checks@\d+\.\d+\.\d+\n")

    def test_checks_chisel_rs_and_the_crates_it_re_exports(self):
        self.assertEqual(len(commands()), 1, commands())
        self.assertEqual(re.findall(r"--package (\S+)", commands()[0]), CHECKED)

    def test_checks_against_crates_io_only(self):
        text = job(workflow(), "semver-checks")
        for forbidden in ("--workspace", "--baseline-rev", "--baseline-root", "--baseline-version"):
            with self.subTest(flag=forbidden):
                self.assertNotIn(forbidden, text)

    def test_publishing_docs_describe_the_check(self):
        docs = (ROOT / "docs" / "publishing.md").read_text()
        self.assertIn(commands()[0], docs)
        self.assertIn(".github/workflows/semver.yml", docs)
        for phrase in ("re-exports", "no stable API of their own", "`#[doc(hidden)]`", "`pub(crate)`"):
            with self.subTest(phrase=phrase):
                self.assertIn(phrase, docs)


if __name__ == "__main__":
    unittest.main()
