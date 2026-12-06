"""Guards for secret scanning (bead crs-wwxa.4).

- No private key material is committed except in the documented public test fixtures below.
  Test keys that tests need are generated at run time; the ones that cannot be (golden data
  that Go produced or that other languages are checked against) are listed here with the
  reason, and the list may not name a file that holds no key any more.
- gitleaks runs on every pull request over its commits, and weekly over the whole history,
  with a pinned version, through a gate job that always reports (crs-rgax).
- `.gitleaks.toml` extends gitleaks' default rules; everything it allows says why.
"""

import re
import subprocess
import unittest
from pathlib import Path

from workflow_jobs import WORKFLOWS, job, jobs, needs, condition, top

ROOT = Path(__file__).resolve().parent.parent
CONFIG = ROOT / ".gitleaks.toml"
WORKFLOW = WORKFLOWS / "secrets.yml"

# A PEM private key block with its body, as a source literal, a JSON string or a file. A mention
# of the header alone (a format string, a doc) has no body and is not key material.
KEY_BODY = re.compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----(?:\\n|\s)*[A-Za-z0-9+/]{40,}")

# path prefix -> why it may hold key material. Every one is public test data.
PUBLIC_TEST_KEYS = {
    "fixtures/": "golden keys derived from fixed seeds (keys.json is generated, fixtures/README.md)",
    "upstream/chisel/share/ccrypto/testdata/": "upstream chisel's own key-format test data",
    "vendor/russh/": "the patched russh's key-format tests (vendor/russh/CHISEL_PATCHES.md)",
    "crates/cli/tests/fixtures/backend.key": "the TLS backend of the CLI's proxy test, with backend.pem",
    "crates/server/src/acme.rs": "an account key written by Go, to prove the PEM round trip",
}


def tracked_files():
    out = subprocess.run(
        ["git", "ls-files", "-z"], cwd=ROOT, capture_output=True, check=True
    ).stdout
    return [p for p in out.decode().split("\0") if p]


def key_files():
    found = []
    for path in tracked_files():
        try:
            text = (ROOT / path).read_text(errors="ignore")
        except (IsADirectoryError, FileNotFoundError):
            continue
        if KEY_BODY.search(text):
            found.append(path)
    return found


class PrivateKeys(unittest.TestCase):
    def test_none_is_committed_outside_the_public_test_fixtures(self):
        stray = [p for p in key_files() if not p.startswith(tuple(PUBLIC_TEST_KEYS))]
        self.assertEqual(stray, [], "generate test keys at run time, or document the fixture here")

    def test_every_listed_fixture_still_holds_a_key(self):
        found = key_files()
        for prefix, why in PUBLIC_TEST_KEYS.items():
            with self.subTest(prefix=prefix):
                self.assertTrue(why)
                self.assertTrue(
                    any(p.startswith(prefix) for p in found),
                    f"{prefix} holds no key: remove it from the list",
                )

    def test_the_detector_sees_a_key_and_not_a_header(self):
        body = "A" * 64
        # Built from parts, so this file holds no key header of its own for a scanner to find.
        ec, plain = "-----BEGIN EC " + "PRIVATE KEY-----", "-----BEGIN " + "PRIVATE KEY-----"
        self.assertTrue(KEY_BODY.search(f"{ec}\n{body}\n"))
        self.assertTrue(KEY_BODY.search(f'"{plain}\\n{body}\\n"'))
        self.assertFalse(KEY_BODY.search(f'"{ec}\\n{{b64}}"'))


class Config(unittest.TestCase):
    def setUp(self):
        self.text = CONFIG.read_text()

    def test_it_extends_the_default_rules(self):
        self.assertRegex(self.text, r"(?m)^useDefault\s*=\s*true")

    def test_every_allowed_path_or_pattern_has_a_reason(self):
        for block in re.split(r"(?m)^\[\[allowlists\]\]", self.text)[1:]:
            self.assertRegex(block, r'(?m)^description\s*=\s*"[^"]{20,}"')


class Workflow(unittest.TestCase):
    def setUp(self):
        self.text = WORKFLOW.read_text()

    def test_pull_requests_and_a_weekly_run_trigger_it(self):
        self.assertIn("pull_request", top(self.text))
        self.assertIn("schedule:", top(self.text))

    def test_gitleaks_is_pinned_and_scans_the_pull_requests_commits_and_the_history(self):
        scan = job(self.text, "gitleaks")
        self.assertRegex(scan, r"gitleaks:v\d+\.\d+\.\d+")
        self.assertNotIn(":latest", scan)
        self.assertIn("--log-opts", scan)
        self.assertIn("fetch-depth: 0", scan)

    def test_a_gate_always_reports(self):
        self.assertEqual(list(jobs(self.text)), ["gitleaks", "gate"])
        gate = job(self.text, "gate")
        self.assertEqual(needs(gate), ["gitleaks"])
        self.assertEqual(condition(gate), "always()")
        self.assertIn("ci-gate verdict", gate)


if __name__ == "__main__":
    unittest.main()
