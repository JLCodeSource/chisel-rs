"""Local build paths honour CARGO_TARGET_DIR (crs-1uzo).

Build output may live outside the repo (a shared cache, one directory per worktree), so nothing
the developer runs may assume `<repo>/target`. The Makefile and the Go tests and tools resolve
the directory from cargo (`CARGO_TARGET_DIR`, else `cargo metadata`'s `target_directory`). CI
workflows keep the default `target/` and are not looked at here.
"""

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# A fixed path to the cargo output, in a recipe, a Go path join or a usage string.
FIXED = re.compile(r"""target/(?:release|debug)|"target"\s*,\s*"(?:release|debug)"|\.\./target\b""")


def sources():
    """The local build surface: the Makefile, the conformance and e2e Go code, the scripts."""
    files = [ROOT / "Makefile"]
    for tree in ("conformance", "e2e"):
        files += [p for p in (ROOT / tree).rglob("*.go")]
    files += [p for p in (ROOT / "scripts").glob("*.py") if not p.name.startswith("test_")]
    return sorted(files)


class BuildPaths(unittest.TestCase):
    def test_no_recipe_test_or_script_hard_codes_the_cargo_output_directory(self):
        found = []
        for path in sources():
            for n, line in enumerate(path.read_text(errors="ignore").splitlines(), 1):
                if FIXED.search(line):
                    found.append(f"{path.relative_to(ROOT)}:{n}: {line.strip()}")
        self.assertEqual(found, [], "ask cargo for target_directory instead (CARGO_TARGET_DIR)")

    def test_the_detector_sees_each_form(self):
        for line in (
            "cp target/release/chisel e2e/bin/chisel-rs",
            'filepath.Join(root, "target", "release", "chisel")',
            'filepath.Abs("../../../target/release/chisel")',
            "--chisel-rs target/debug/chisel",
        ):
            self.assertRegex(line, FIXED)
        self.assertIsNone(FIXED.search("cargo metadata --format-version 1 --no-deps"))


if __name__ == "__main__":
    unittest.main()
