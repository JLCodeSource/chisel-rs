"""Tests for scripts/unsafe-check, the unsafe-code inventory gate (bead crs-wwxa.5)."""

import tempfile
import unittest
from pathlib import Path

from script_module import load_script

ROOT = Path(__file__).resolve().parent.parent
gate = load_script(ROOT / "scripts" / "unsafe-check")

SAFE_BLOCK = "fn f() {\n    // SAFETY: it is fine.\n    let _ = unsafe { 1 };\n}\n"
TEST_FN = "#[test]\nfn it_runs_the_unsafe() {}\n"


def tree(files):
    root = Path(tempfile.mkdtemp())
    for name, body in files.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(body)
    return root


def crate(name, lib, extra=None):
    files = {f"crates/{name}/Cargo.toml": "[package]\n", f"crates/{name}/src/lib.rs": lib}
    files.update(extra or {})
    return files


FORBID = "#![forbid(unsafe_code)]\n"
DENY = "#![deny(unsafe_code)]\n"


class Scan(unittest.TestCase):
    def test_comments_and_strings_do_not_count(self):
        text = '// unsafe\n/* unsafe /* unsafe */ */\nlet s = "unsafe \\" unsafe";\n#![forbid(unsafe_code)]\n'
        self.assertNotIn("unsafe", gate.blank_comments_and_strings(text).replace("unsafe_code", ""))

    def test_a_clean_forbidding_crate_passes(self):
        self.assertEqual(gate.check(tree(crate("a", FORBID + "fn f() {}\n"))), [])

    def test_a_crate_that_does_not_forbid_is_named(self):
        problems = gate.check(tree(crate("a", "fn f() {}\n")))
        self.assertEqual(problems, ["crates/a/src/lib.rs: needs #![forbid(unsafe_code)]"])

    def test_every_root_of_a_crate_needs_the_attribute(self):
        files = crate("a", FORBID, {"crates/a/src/main.rs": "fn main() {}\n"})
        self.assertEqual(
            gate.check(tree(files)), ["crates/a/src/main.rs: needs #![forbid(unsafe_code)]"]
        )


class Listed(unittest.TestCase):
    def files(self, lib=DENY + SAFE_BLOCK, sites="crates/a/src/lib.rs 1 it_runs_the_unsafe\n"):
        return crate(
            "a", lib, {"crates/a/tests/t.rs": TEST_FN, "docs/security/unsafe-sites.txt": sites}
        )

    def test_a_listed_documented_tested_unsafe_passes(self):
        self.assertEqual(gate.check(tree(self.files())), [])

    def test_a_new_unsafe_is_refused(self):
        problems = gate.check(tree(self.files(sites="")))
        self.assertEqual(len(problems), 1)
        self.assertIn("not in docs/security/unsafe-sites.txt", problems[0])

    def test_a_second_unsafe_in_a_listed_file_is_refused(self):
        lib = DENY + SAFE_BLOCK + SAFE_BLOCK
        problems = gate.check(tree(self.files(lib=lib)))
        self.assertEqual(problems, ["crates/a/src/lib.rs: 2 unsafe, docs/security/unsafe-sites.txt says 1"])

    def test_an_unsafe_without_a_safety_comment_is_refused(self):
        lib = DENY + "fn f() {\n    let _ = unsafe { 1 };\n}\n"
        problems = gate.check(tree(self.files(lib=lib)))
        self.assertEqual(problems, ["crates/a/src/lib.rs:3: unsafe without a // SAFETY: comment"])

    def test_a_missing_test_is_refused(self):
        sites = "crates/a/src/lib.rs 1 no_such_test\n"
        problems = gate.check(tree(self.files(sites=sites)))
        self.assertEqual(problems, ["crates/a/src/lib.rs: the test 'no_such_test' does not exist"])

    def test_a_listed_file_without_unsafe_is_refused(self):
        problems = gate.check(tree(self.files(lib=FORBID + "fn f() {}\n")))
        self.assertEqual(
            problems,
            ["crates/a/src/lib.rs: listed in docs/security/unsafe-sites.txt but has no unsafe; remove the line"],
        )

    def test_a_crate_with_unsafe_must_deny_it(self):
        problems = gate.check(tree(self.files(lib=SAFE_BLOCK)))
        self.assertEqual(problems, ["crates/a/src/lib.rs: needs #![deny(unsafe_code)]"])


class ThisRepository(unittest.TestCase):
    def test_the_inventory_is_in_step_with_the_tree(self):
        self.assertEqual(gate.check(ROOT), [])


if __name__ == "__main__":
    unittest.main()
