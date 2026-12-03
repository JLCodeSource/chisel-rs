"""Guard (bead crs-cl3.4): our changes inside upstream/chisel/ are exactly the ones UPSTREAM.md lists.

UPSTREAM.md names the upstream commit that upstream/chisel/ was last synced to ("Current
upstream"), and lists every difference from it in three sections:

- "### New files": paths upstream does not have (A);
- "### Edited upstream files": upstream paths we changed (M);
- "### Upstream files not kept here": upstream paths that are absent here (D), because a root
  file took over their role.

The test diffs that commit's tree against HEAD:upstream/chisel and requires the three lists to
match it exactly, both ways: no unlisted change, and no listed entry that no longer differs.
Entries may use shell globs (`share/ccrypto/testdata/*.pem`). It needs the full history (the
upstream commit is in it); CI checks out with fetch-depth 0.
"""

import fnmatch
import re
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
UPSTREAM_MD = ROOT / "UPSTREAM.md"
SECTIONS = {
    "A": "### New files",
    "M": "### Edited upstream files",
    "D": "### Upstream files not kept here",
}


def git(*args):
    return subprocess.run(["git", "-C", str(ROOT), *args], check=True,
                          capture_output=True, text=True).stdout


def current_upstream(text):
    """(tag, sha) from the `Current upstream: `vX` (`sha`)` line."""
    m = re.search(r"^Current upstream: `(v[^`]+)` \(`([0-9a-f]{40})`\)", text, re.M)
    return m.groups() if m else None


def listed(text, heading):
    """The backticked path patterns of each bullet under `heading`, up to the next heading."""
    start = text.index(heading + "\n") + len(heading) + 1
    nxt = re.search(r"^#{2,3} ", text[start:], re.M)
    body = text[start: start + nxt.start()] if nxt else text[start:]
    patterns = []
    for line in body.splitlines():
        if line.startswith("- "):
            head = line[2:].split(": ", 1)[0]
            patterns += re.findall(r"`([^`]+)`", head)
    return patterns


def actual(sha):
    """{status: [path]} for sha's tree against HEAD:upstream/chisel."""
    out = git("diff", "--no-renames", "--name-status", f"{sha}^{{tree}}", "HEAD:upstream/chisel")
    changes = {"A": [], "M": [], "D": []}
    for line in out.splitlines():
        status, path = line.split("\t", 1)
        changes.setdefault(status, []).append(path)
    return changes


class UpstreamTree(unittest.TestCase):
    def setUp(self):
        self.text = UPSTREAM_MD.read_text()

    def base(self):
        base = current_upstream(self.text)
        self.assertIsNotNone(base, "UPSTREAM.md has no `Current upstream: `vX` (`<40-hex sha>`)` line")
        tag, sha = base
        present = subprocess.run(["git", "-C", str(ROOT), "cat-file", "-e", f"{sha}^{{commit}}"],
                                 capture_output=True).returncode == 0
        self.assertTrue(present, f"upstream {tag} ({sha}) is not in this clone: it needs the "
                                 "full history (git fetch --unshallow; CI: fetch-depth: 0)")
        return sha

    def test_the_lists_are_exactly_our_changes_inside_upstream_chisel(self):
        changes = actual(self.base())
        self.assertEqual(set(changes), set(SECTIONS), f"unexpected change kinds: {changes}")
        for status, heading in SECTIONS.items():
            self.assertIn(heading + "\n", self.text, f"UPSTREAM.md has no {heading!r} section")
            patterns = listed(self.text, heading)
            paths = changes[status]
            unlisted = [p for p in paths if not any(fnmatch.fnmatchcase(p, g) for g in patterns)]
            stale = [g for g in patterns if not any(fnmatch.fnmatchcase(p, g) for p in paths)]
            self.assertEqual(unlisted, [], f"{heading}: changed in upstream/chisel but not listed")
            self.assertEqual(stale, [], f"{heading}: listed but not a change against upstream")


if __name__ == "__main__":
    unittest.main()
