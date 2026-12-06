"""Guard: the repository has a security policy (bead crs-wwxa.13).

- SECURITY.md exists and names the private route (GitHub private vulnerability reporting),
  the supported versions and the upstream Go chisel's own tracker.
- README.md links it.
- docs/publishing.md documents the advisory and patch-release flow.
"""

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def read(name: str) -> str:
    return (ROOT / name).read_text(encoding="utf-8")


class SecurityPolicy(unittest.TestCase):
    def test_security_md_names_the_private_reporting_route(self):
        text = read("SECURITY.md")
        self.assertIn("private vulnerability reporting", text.lower())
        self.assertIn("https://github.com/JLCodeSource/chisel-rs/security", text)
        self.assertNotIn("open a public issue", text.lower().replace("do not open a public issue", ""))

    def test_security_md_states_supported_versions_and_scope(self):
        text = read("SECURITY.md")
        self.assertIn("Supported versions", text)
        self.assertIn("jpillora/chisel", text)

    def test_readme_links_security_md(self):
        self.assertIn("(SECURITY.md)", read("README.md"))

    def test_publishing_documents_the_advisory_flow(self):
        text = read("docs/publishing.md").lower()
        for needed in ("security advisory", "private fork", "rustsec", "cve"):
            self.assertIn(needed, text, needed)


if __name__ == "__main__":
    unittest.main()
