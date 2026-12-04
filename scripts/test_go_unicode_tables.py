"""Tests for scripts/go-unicode-tables: the checked-in Go \\p tables are what Go generates.

Runs the real generator, so it needs `go` (the toolchain upstream/chisel pins is fetched if
missing).
"""

import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "go-unicode-tables"
TABLES = Path("crates") / "core" / "src" / "go_regex" / "unicode_tables.rs"


def run(*args):
    return subprocess.run([sys.executable, str(SCRIPT), *args], capture_output=True, text=True)


class GoUnicodeTablesTest(unittest.TestCase):
    def test_checked_in_tables_match_go(self):
        r = run("--check")
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_stale_tables_fail_check_until_written(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for path in (Path("upstream") / "chisel" / "go.mod", Path("scripts") / "go_unicode_tables.go"):
                (root / path).parent.mkdir(parents=True, exist_ok=True)
                shutil.copy(ROOT / path, root / path)
            (root / TABLES).parent.mkdir(parents=True)
            (root / TABLES).write_text("// stale\n")
            r = run("--root", tmp, "--check")
            self.assertEqual(r.returncode, 1)
            self.assertIn("--write", r.stderr)
            self.assertEqual(run("--root", tmp, "--write").returncode, 0)
            self.assertEqual(run("--root", tmp, "--check").returncode, 0)
            self.assertEqual((root / TABLES).read_text(), (ROOT / TABLES).read_text())


if __name__ == "__main__":
    unittest.main()
