"""Black-box tests for scripts/behaviour-check.

Each test builds a throwaway tree (docs/behaviour.md, conformance/*_test.go,
conformance/expectations/*.txt) and runs the script over it with --root.
"""

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "behaviour-check"
COMBOS = ("go-go", "rust-go", "go-rust", "rust-rust")

START = "<!-- SUMMARY:START -->"
END = "<!-- SUMMARY:END -->"

DOC = """# Behaviour catalogue

## 1. First area

| ID | Behaviour | Go source | Conformance | Rust today |
|---|---|---|---|---|
| B-001 | covered everywhere | `a.go:1` | `TestAlpha` | ✅ |
| B-002 | covered, one combo missing | `a.go:2` | `TestAlpha`, `TestBeta` | ✅ |
| B-003 | not testable | `a.go:3` | n/a (build time) | n/a |
| B-004 | nothing yet | `a.go:4` | UNCOVERED | ❌ |
| B-005 | partly | `a.go:5` | `TestAlpha`. Timeout UNCOVERED | ⚠️ |

## 2. Second area

| ID | Variable | Read by | Default | Go source | Conformance | Rust today |
|---|---|---|---|---|---|---|
| B-010 | `X` | server | none | `b.go:1` | `TestGamma` | ✅ |
| B-011 | `Y` | server | none | `b.go:2` | `TestAlpha`, `…Suffix` | ✅ |

{start}
{end}
"""

GO = "package conformance\n\n" + "".join(
    f"func {n}(t *testing.T) {{}}\n" for n in ("TestAlpha", "TestBeta", "TestGamma", "TestOrphan")
)


def make_tree(root, doc=DOC, go=GO, expectations=None):
    root = Path(root)
    (root / "docs").mkdir()
    (root / "conformance" / "expectations").mkdir(parents=True)
    (root / "docs" / "behaviour.md").write_text(doc.format(start=START, end=END))
    (root / "conformance" / "a_test.go").write_text(go)
    expectations = expectations or {}
    default = ["TestAlpha", "TestBeta", "TestGamma", "TestOrphan"]
    for combo in COMBOS:
        names = expectations.get(combo, default)
        (root / "conformance" / "expectations" / f"{combo}.txt").write_text(
            "".join(n + "\n" for n in sorted(names))
        )
    return root


def run(root, *args):
    return subprocess.run(
        [sys.executable, str(SCRIPT), "--root", str(root), *args],
        capture_output=True,
        text=True,
    )


class BehaviourCheck(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.tmp = Path(self._tmp.name)

    def tree(self, **kw):
        return make_tree(self.tmp, **kw)

    def check_with_row(self, row):
        """`--check` over the catalogue with `row` added to the first area."""
        root = self.tree(doc=DOC.replace("| B-005 |", f"{row}\n| B-005 |"))
        run(root, "--write")
        return run(root, "--check")

    def summary(self, root):
        text = (root / "docs" / "behaviour.md").read_text()
        return text.split(START)[1].split(END)[0]

    def test_write_regenerates_summary_counts_per_area(self):
        root = self.tree()
        r = run(root, "--write")
        self.assertEqual(r.returncode, 0, r.stderr)
        s = self.summary(root)
        self.assertIn("| First area | 3 | 1 | 0 | 4 |", s)
        self.assertIn("| Second area | 2 | 0 | 0 | 2 |", s)
        self.assertIn("| **Total** | **5** | **1** | **0** | **6** |", s)

    def test_uncovered_list_names_rows_and_marks_partial(self):
        root = self.tree()
        run(root, "--write")
        s = self.summary(root)
        self.assertIn("* B-004: nothing yet", s)
        self.assertIn("* B-005 (partial): partly", s)
        self.assertNotIn("B-003", s)

    def test_not_passing_in_all_four_combos_is_counted_and_listed(self):
        root = self.tree(expectations={"rust-go": ["TestAlpha", "TestGamma", "TestOrphan"]})
        run(root, "--write")
        s = self.summary(root)
        self.assertIn("| First area | 3 | 1 | 1 | 4 |", s)
        self.assertIn("* B-002: TestBeta (missing from rust-go)", s)

    def test_slow_lane_tests_are_checked_against_slow_expectations(self):
        doc = DOC.replace("| `TestGamma` | ✅ |", "| `TestGamma`, `TestSlowDelta` | ✅ |")
        root = self.tree(doc=doc, go=GO + "func TestSlowDelta(t *testing.T) {}\n")
        slow = root / "conformance" / "expectations" / "slow"
        slow.mkdir()
        for combo in COMBOS:
            (slow / f"{combo}.txt").write_text("TestSlowDelta\n" if combo != "rust-go" else "")
        run(root, "--write")
        s = self.summary(root)
        self.assertIn("* B-010: TestSlowDelta (missing from rust-go)", s)
        self.assertNotIn("go-go", s.split("B-010")[1].split("\n")[0])

    def test_check_passes_after_write(self):
        root = self.tree()
        run(root, "--write")
        r = run(root, "--check")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_check_fails_on_stale_summary(self):
        root = self.tree()
        run(root, "--write")
        doc = root / "docs" / "behaviour.md"
        doc.write_text(doc.read_text().replace("| First area | 3 |", "| First area | 4 |"))
        r = run(root, "--check")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("stale", r.stderr)

    def test_check_fails_on_unknown_test_name(self):
        root = self.tree(go=GO.replace("TestBeta", "TestRenamed"))
        run(root, "--write")
        r = run(root, "--check")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("B-002", r.stderr)
        self.assertIn("TestBeta", r.stderr)

    def checked(self, doc):
        """`--check` over a catalogue `doc`, after `--write`, so only its rows can fail it."""
        root = self.tree(doc=doc)
        run(root, "--write")
        return run(root, "--check")

    def test_check_fails_on_a_duplicate_b_number(self):
        # Parallel PRs add rows in different places, which git merges without a conflict.
        dup = DOC.replace("| B-010 | `X`", "| B-002 | `X`")
        r = self.checked(dup)
        self.assertNotEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("B-002", r.stderr)
        self.assertIn("already used", r.stderr)

    def test_check_names_every_duplicate_with_its_lines(self):
        dup = DOC.replace("| B-010 | `X`", "| B-001 | `X`").replace("| B-011 | `Y`", "| B-001 | `Y`")
        r = self.checked(dup)
        self.assertEqual(r.stderr.count("B-001"), 2, r.stderr)
        self.assertIn("line", r.stderr)

    def test_check_fails_on_numbers_out_of_order_in_a_table(self):
        swapped = DOC.replace("| B-003 |", "| B-9003 |")
        r = self.checked(swapped)
        self.assertNotEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("B-004", r.stderr)
        self.assertIn("after B-9003", r.stderr)

    def test_check_allows_a_lower_number_in_another_table_and_gaps(self):
        # Tables are by topic: a row's number is only ordered within its own table.
        other = DOC.replace("| B-010 | `X`", "| B-110 | `X`").replace("| B-011 | `Y`", "| B-111 | `Y`")
        gaps = other.replace("| B-005 |", "| B-050 |")
        self.assertEqual(self.checked(gaps).returncode, 0)

    def test_check_ignores_ellipsis_shorthand(self):
        root = self.tree()
        run(root, "--write")
        self.assertNotIn("Suffix", run(root, "--check").stderr)

    def test_check_fails_on_two_rows_with_the_same_text(self):
        # A renumbering leftover: the same row under two numbers (crs-uh0f).
        r = self.check_with_row("| B-006 | covered everywhere | `a.go:1` | `TestAlpha` | ✅ |")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("B-001", r.stderr)
        self.assertIn("B-006", r.stderr)
        self.assertIn("same text", r.stderr)

    def test_check_accepts_rows_that_differ_in_any_cell(self):
        r = self.check_with_row("| B-006 | covered everywhere | `a.go:99` | `TestAlpha` | ✅ |")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_report_lists_per_item_combo_status_and_orphan_tests(self):
        root = self.tree(expectations={"go-rust": ["TestAlpha", "TestGamma", "TestOrphan"]})
        r = run(root)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("B-002", r.stdout)
        self.assertIn("TestBeta", r.stdout)
        self.assertIn("go-rust", r.stdout)
        self.assertIn("not referenced by any row", r.stdout)
        self.assertIn("TestOrphan", r.stdout)

    def test_truncated_descriptions_cut_at_word_boundary(self):
        long = " ".join(["alpha"] * 17 + ["server", "tail"])  # 'server' straddles col 88-90
        doc = DOC.replace("| B-004 | nothing yet |", f"| B-004 | {long} |")
        root = self.tree(doc=doc)
        run(root, "--write")
        line = next(l for l in self.summary(root).splitlines() if l.startswith("* B-004"))
        words = line.split(": ", 1)[1].removesuffix(" …").split()
        self.assertTrue(set(words) <= {"alpha", "server", "tail"}, line)
        self.assertTrue(line.endswith(" …"), line)

    def test_write_derives_summary_from_rows_not_from_old_hand_written_text(self):
        stale = (
            "| Area | Covered | UNCOVERED | Total |\n| **Total** | **100** | **16** | **116** |\n"
            "* B-001: UNCOVERED (hand-written, wrong)\n"
        )
        doc = DOC.replace("{start}\n{end}", "{start}\n" + stale + "{end}")
        root = self.tree(doc=doc)
        run(root, "--write")
        s = self.summary(root)
        self.assertNotIn("hand-written", s)
        self.assertNotIn("**100**", s)
        self.assertNotIn("* B-001", s)
        self.assertIn("| **Total** | **5** | **1** | **0** | **6** |", s)

    def test_write_is_idempotent(self):
        root = self.tree()
        run(root, "--write")
        first = (root / "docs" / "behaviour.md").read_text()
        run(root, "--write")
        self.assertEqual(first, (root / "docs" / "behaviour.md").read_text())


EXT_DOC = DOC.replace(
    "## 2. Second area",
    """## 3. Extensions (chisel-rs only)

| ID | Behaviour | Go source | Conformance | Rust today |
|---|---|---|---|---|
| B-020 | extension behaviour | n/a (extension) | `TestExtOne` (rust-rust), `TestExtTwo` | ✅ |

## 2. Second area""",
)
EXT_GO = "package ext\n\n" + "".join(
    f"func {n}(t *testing.T) {{}}\n" for n in ("TestExtOne", "TestExtTwo")
)
EXT_LOOSE = EXT_GO + "func TestExtLoose(t *testing.T) {}\n"


def add_ext(root, expectations=None, go=EXT_GO):
    """The extension suite: conformance/ext/*_test.go and expectations/ext/<combo>.txt."""
    root = Path(root)
    (root / "conformance" / "ext").mkdir()
    (root / "conformance" / "ext" / "a_test.go").write_text(go)
    (root / "conformance" / "expectations" / "ext").mkdir()
    expectations = expectations or {"rust-rust": ["TestExtOne", "TestExtTwo"]}
    for combo in COMBOS:
        names = expectations.get(combo, [])
        (root / "conformance" / "expectations" / "ext" / f"{combo}.txt").write_text(
            "# the extension suite\n" + "".join(n + "\n" for n in sorted(names))
        )
    return root


class ExtensionSuite(unittest.TestCase):
    """Decision 0005 section 6: rows for extension tests resolve against conformance/ext and
    conformance/expectations/ext, not the parity suite."""

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.tmp = Path(self._tmp.name)

    def tree(self, expectations=None, ext_go=EXT_GO, doc=EXT_DOC):
        root = make_tree(self.tmp, doc=doc)
        return add_ext(root, expectations, ext_go)

    def summary(self, root):
        text = (root / "docs" / "behaviour.md").read_text()
        return text.split(START)[1].split(END)[0]

    def test_a_row_naming_an_extension_test_is_found_in_conformance_ext(self):
        root = self.tree()
        run(root, "--write")
        r = run(root, "--check")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_check_fails_on_an_unknown_extension_test(self):
        root = self.tree(ext_go=EXT_GO.replace("TestExtTwo", "TestExtRenamed"))
        run(root, "--write")
        r = run(root, "--check")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("B-020", r.stderr)
        self.assertIn("TestExtTwo", r.stderr)

    def test_check_fails_on_an_extension_test_no_ext_expectations_file_lists(self):
        root = self.tree(expectations={"rust-rust": ["TestExtOne"]})
        run(root, "--write")
        r = run(root, "--check")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("B-020", r.stderr)
        self.assertIn("TestExtTwo", r.stderr)
        self.assertIn("expectations/ext", r.stderr)

    def test_extension_tests_are_not_reported_as_missing_from_parity_combos(self):
        root = self.tree()
        run(root, "--write")
        s = self.summary(root)
        self.assertIn("| Extensions (chisel-rs only) | 1 | 0 | 0 | 1 |", s)
        self.assertNotIn("B-020:", s)

    def test_check_fails_on_an_extension_test_no_row_references(self):
        """Every extension test is documented: a new one needs a row in section 14."""
        root = self.tree(
            expectations={"rust-rust": ["TestExtOne", "TestExtTwo", "TestExtLoose"]},
            ext_go=EXT_LOOSE,
        )
        run(root, "--write")
        r = run(root, "--check")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("TestExtLoose", r.stderr)
        self.assertIn("no row", r.stderr)
        self.assertNotIn("TestExtOne", r.stderr)

    def test_parity_tests_need_no_row(self):
        """Only the extension suite is held to one row per test: parity tests may be orphans."""
        root = self.tree()
        run(root, "--write")
        self.assertEqual(run(root, "--check").returncode, 0)

    def test_report_names_the_combos_that_run_an_extension_test_and_orphans(self):
        root = self.tree(
            expectations={"rust-rust": ["TestExtOne", "TestExtTwo", "TestExtLoose"], "rust-go": ["TestExtOne"]},
            ext_go=EXT_LOOSE,
        )
        r = run(root)
        self.assertEqual(r.returncode, 0, r.stderr)
        line = next(l for l in r.stdout.splitlines() if "TestExtOne" in l)
        self.assertIn("rust-go", line)
        self.assertIn("rust-rust", line)
        self.assertIn("TestExtLoose", r.stdout.split("not referenced by any row")[1])


if __name__ == "__main__":
    unittest.main()
