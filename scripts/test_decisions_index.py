"""Black-box tests for scripts/decisions-index.

Each test builds a throwaway tree (README.md, docs/architecture.md, docs/decisions/) and runs the
script over it with --root. The last one runs it over this repository.
"""

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "decisions-index"
REPO = SCRIPT.parent.parent

README = "# t\n\n[architecture](docs/architecture.md)\n[decisions](docs/decisions/README.md)\n"
INDEX = """# Decisions

| # | Title | Status | Summary |
|---|---|---|---|
| [0001](0001-first.md) | First | accepted | one |
| [0002](0002-second.md) | Second | proposed, amended by [0003](0003-third.md) | two |
| [0003](0003-third.md) | Third | accepted | three |
"""


def decision(number, title, status):
    return f"# {number}: {title}\n\nStatus: {status} (bead x).\n"


def tree(root, index=INDEX):
    (root / "README.md").write_text(README)
    (root / "docs" / "decisions").mkdir(parents=True)
    (root / "docs" / "architecture.md").write_text("# a\n\n[d](decisions/0001-first.md)\n")
    d = root / "docs" / "decisions"
    (d / "README.md").write_text(index)
    (d / "0001-first.md").write_text(decision("0001", "First", "accepted"))
    (d / "0002-second.md").write_text(decision("0002", "Second", "proposed"))
    (d / "0003-third.md").write_text(decision("0003", "Third", "accepted and implemented"))


def run(root):
    return subprocess.run(
        [sys.executable, str(SCRIPT), "--root", str(root)], capture_output=True, text=True
    )


class DecisionsIndex(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.addCleanup(self._tmp.cleanup)

    def fails_with(self, text):
        result = run(self.root)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn(text, result.stderr)

    def test_a_matching_tree_passes(self):
        tree(self.root)
        result = run(self.root)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_a_decision_missing_from_the_index_fails(self):
        tree(self.root, INDEX.replace("| [0003](0003-third.md) | Third | accepted | three |\n", ""))
        self.fails_with("0003-third.md is not listed")

    def test_a_row_for_a_missing_file_fails(self):
        tree(self.root, INDEX + "| [0004](0004-gone.md) | Gone | accepted | x |\n")
        self.fails_with("0004-gone.md does not exist")

    def test_a_stale_title_fails(self):
        tree(self.root, INDEX.replace("| First |", "| Old title |"))
        self.fails_with("is titled 'First'")

    def test_a_stale_status_fails(self):
        tree(self.root, INDEX.replace("| accepted | one", "| proposed | one"))
        self.fails_with("has Status 'accepted'")

    def test_an_amending_decision_must_exist(self):
        tree(self.root, INDEX.replace("[0003](0003-third.md) |", "[0009](0009-x.md) |", 1))
        self.fails_with("names decision 0009")

    def test_a_duplicate_row_fails(self):
        tree(self.root, INDEX + "| [0001](0001-first.md) | First | accepted | again |\n")
        self.fails_with("listed twice")

    def test_a_missing_index_fails(self):
        tree(self.root)
        (self.root / "docs" / "decisions" / "README.md").unlink()
        self.fails_with("README.md is missing")

    def test_the_readme_must_link_both_documents(self):
        tree(self.root)
        (self.root / "README.md").write_text("# t\n")
        self.fails_with("README.md does not link docs/architecture.md")

    def test_a_broken_link_in_the_architecture_fails(self):
        tree(self.root)
        (self.root / "docs" / "architecture.md").write_text("[x](decisions/0099-no.md)\n")
        self.fails_with("broken link decisions/0099-no.md")

    def test_this_repository_is_in_sync(self):
        result = run(REPO)
        self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
