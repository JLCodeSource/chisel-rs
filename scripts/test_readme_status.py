"""Black-box tests for scripts/readme-status.

Each test builds a throwaway tree (conformance/expectations, docs/behaviour.md, README.md) and
runs the script over it with --root.
"""

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "readme-status"
COMBOS = ("go-go", "rust-go", "go-rust", "rust-rust")
START = "<!-- STATUS:START -->"
END = "<!-- STATUS:END -->"

BEHAVIOUR = """# Behaviour

## Summary

<!-- SUMMARY:START -->
| Area | Covered | UNCOVERED | Not in all four combos | Total |
|---|---|---|---|---|
| **Total** | **113** | **2** | **1** | **115** |
<!-- SUMMARY:END -->
"""

README = f"# t\n\n## Status\n\n{START}\nold\n{END}\n\ntail\n"


def tree(root, tests, missing=(), slow=("TestSlow",)):
    exp = root / "conformance" / "expectations"
    (exp / "slow").mkdir(parents=True)
    for combo in COMBOS:
        names = [t for t in tests if not (combo == "rust-rust" and t in missing)]
        (exp / f"{combo}.txt").write_text("# header\n" + "".join(n + "\n" for n in names))
        (exp / "slow" / f"{combo}.txt").write_text("# slow\n" + "".join(n + "\n" for n in slow))
    (root / "docs").mkdir()
    (root / "docs" / "behaviour.md").write_text(BEHAVIOUR)
    (root / "README.md").write_text(README)


def run(root, *args):
    return subprocess.run(
        [sys.executable, str(SCRIPT), "--root", str(root), *args],
        capture_output=True,
        text=True,
    )


class ReadmeStatus(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.addCleanup(self._tmp.cleanup)

    def readme(self):
        return (self.root / "README.md").read_text()

    def test_write_reports_parity_per_combo_and_behaviour_totals(self):
        tree(self.root, ["TestA", "TestB", "TestC"], missing=["TestC"])
        self.assertEqual(run(self.root, "--write").returncode, 0)
        text = self.readme()
        self.assertIn("| Go | Go | 3/3 |", text)
        self.assertIn("| Rust | Go | 3/3 |", text)
        self.assertIn("| Rust | Rust | 2/3 |", text)
        self.assertIn("113 of 115", text)
        self.assertIn("2 uncovered", text)
        self.assertTrue(text.startswith("# t\n"))
        self.assertTrue(text.endswith("tail\n"))
        self.assertNotIn("old", text)

    def test_tests_outside_the_go_baseline_do_not_count(self):
        tree(self.root, ["TestA"])
        extra = self.root / "conformance" / "expectations" / "rust-rust.txt"
        extra.write_text(extra.read_text() + "TestRustOnly\n")
        self.assertEqual(run(self.root, "--write").returncode, 0)
        self.assertIn("| Rust | Rust | 1/1 |", self.readme())

    def test_slow_lane_is_counted_separately(self):
        tree(self.root, ["TestA"], slow=("TestS1", "TestS2"))
        run(self.root, "--write")
        self.assertIn("2 slow-lane", self.readme())

    def test_check_passes_when_fresh_and_fails_when_stale(self):
        tree(self.root, ["TestA", "TestB"])
        self.assertEqual(run(self.root, "--check").returncode, 1)
        run(self.root, "--write")
        self.assertEqual(run(self.root, "--check").returncode, 0)
        exp = self.root / "conformance" / "expectations" / "go-go.txt"
        exp.write_text(exp.read_text() + "TestC\n")
        stale = run(self.root, "--check")
        self.assertEqual(stale.returncode, 1)
        self.assertIn("readme-status --write", stale.stderr)

    def test_missing_markers_is_an_error(self):
        tree(self.root, ["TestA"])
        (self.root / "README.md").write_text("# no markers\n")
        self.assertEqual(run(self.root, "--write").returncode, 2)


if __name__ == "__main__":
    unittest.main()
