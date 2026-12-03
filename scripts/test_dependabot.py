"""Guards for .github/dependabot.yml (bead crs-bme).

- upstream/chisel is the Go reference implementation; its go.mod only moves with an
  upstream jpillora/chisel merge (UPSTREAM.md), so Dependabot must never propose bumps there.
- conformance/ has its own go.mod and keeps gomod updates.
- The Rust workspace at the root gets cargo updates; vendor/russh (the patched fork,
  vendor/russh/CHISEL_PATCHES.md) is updated by hand and is excluded.
- GitHub Actions keep their updates. Minor and patch bumps are grouped to cut PR noise.

Parsed as text (the other workflow guards do the same), so no YAML library is needed.
"""

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CONFIG = ROOT / ".github" / "dependabot.yml"


def entries(text):
    """The `updates:` entries as {"ecosystem", "directories", "text"} dicts.

    `directories` merges the `directory:` value and any `directories:` list.
    """
    body = text[text.index("\nupdates:\n"):]
    blocks = re.split(r"^  - (?=package-ecosystem:)", body, flags=re.M)[1:]
    found = []
    for block in blocks:
        ecosystem = re.match(r'package-ecosystem:\s*"?([\w-]+)"?', block).group(1)
        directory = re.search(r'^\s+directory:\s*"([^"]+)"', block, re.M)
        dirs = [directory.group(1)] if directory else []
        listed = re.search(r"^\s+directories:\n((?:\s+- .*\n)+)", block, re.M)
        if listed:
            dirs += re.findall(r'- "([^"]+)"', listed.group(1))
        found.append({"ecosystem": ecosystem, "directories": dirs, "text": block})
    return found


class Dependabot(unittest.TestCase):
    def setUp(self):
        self.entries = entries(CONFIG.read_text())

    def entry(self, ecosystem, directory):
        matches = [
            e for e in self.entries
            if e["ecosystem"] == ecosystem and directory in e["directories"]
        ]
        self.assertEqual(len(matches), 1, f"one {ecosystem} entry for {directory}")
        return matches[0]

    def assert_no_entry_under(self, top):
        """No entry of any ecosystem points into the top-level directory `top`."""
        for e in self.entries:
            for d in e["directories"]:
                self.assertFalse(d.strip("/").startswith(top), f"{e['ecosystem']} {d}")

    def test_never_bumps_the_go_reference_implementation(self):
        self.assert_no_entry_under("upstream")

    def test_conformance_keeps_gomod_updates(self):
        self.assertTrue((ROOT / "conformance" / "go.mod").is_file())
        self.entry("gomod", "/conformance")

    def test_rust_workspace_gets_cargo_updates_without_vendor_russh(self):
        cargo = self.entry("cargo", "/")
        self.assertRegex(cargo["text"], r'exclude-paths:\n\s+- "vendor/\*\*"')
        self.assert_no_entry_under("vendor")

    def test_github_actions_keep_updates(self):
        self.entry("github-actions", "/")

    def test_minor_and_patch_updates_are_grouped(self):
        for e in self.entries:
            self.assertRegex(
                e["text"],
                r'groups:\n(?:.*\n)*?\s+update-types:\s*\["minor", "patch"\]',
                e["ecosystem"],
            )


if __name__ == "__main__":
    unittest.main()
