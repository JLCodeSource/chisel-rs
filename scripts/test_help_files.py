"""The CLI embeds its help screens with include_str!, so every one of them must be in the
published crate, and must read the same on every checkout (crs-7s0m)."""

import re
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CLI = ROOT / "crates" / "cli"


def help_files():
    return sorted(p for p in (CLI / "src" / "help").rglob("*") if p.is_file())


def include_regex(pattern):
    """One anchored `include` pattern as cargo reads it: `**/` crosses folders, `*` does not."""
    parts = re.split(r"(\*\*/|\*)", pattern.removeprefix("/"))
    return "".join({"**/": "(?:.*/)?", "*": "[^/]*"}.get(p, re.escape(p)) for p in parts)


class HelpFiles(unittest.TestCase):
    def test_every_help_file_is_in_the_published_crate(self):
        manifest = (CLI / "Cargo.toml").read_text(encoding="utf-8")
        include = re.search(r"(?m)^include = \[(.*)\]$", manifest).group(1)
        patterns = [include_regex(p) for p in re.findall(r'"([^"]+)"', include)]
        missing = [
            name
            for name in (p.relative_to(CLI).as_posix() for p in help_files())
            if not any(re.fullmatch(p, name) for p in patterns)
        ]
        self.assertEqual(missing, [], "not in crates/cli/Cargo.toml's include list")

    def test_help_files_are_checked_out_with_lf_everywhere(self):
        names = [p.relative_to(ROOT).as_posix() for p in help_files()]
        out = subprocess.run(
            ["git", "check-attr", "eol", "--", *names],
            cwd=ROOT, check=True, capture_output=True, text=True,
        ).stdout
        unpinned = [line.split(":")[0] for line in out.splitlines() if not line.endswith(": eol: lf")]
        self.assertEqual(unpinned, [], "pin these to eol=lf in .gitattributes")


if __name__ == "__main__":
    unittest.main()
