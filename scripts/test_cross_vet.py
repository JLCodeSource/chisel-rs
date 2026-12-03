"""Tests for scripts/cross-vet, the cross-OS compile gate (bead crs-2wq).

PR 151 put a syscall.Flock call in an untagged conformance harness file. Flock does not exist
on Windows, the macOS and Windows lanes don't gate pull requests, so main's Windows harness
stopped compiling. scripts/cross-vet runs `GOOS=windows go vet ./...` and `GOOS=darwin go vet
./...` over each Go module, so the Linux PR checks catch that class of break in seconds.

Each black-box test builds a throwaway Go module and runs the script over it.
"""

import os
import re
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "cross-vet"
CONFORMANCE_CI = ROOT / ".github" / "workflows" / "conformance.yml"

GO_MOD = "module example.com/crossvet\n\ngo 1.21\n"


def make_module(root, files):
    root = Path(root)
    (root / "go.mod").write_text(GO_MOD)
    for name, body in files.items():
        (root / name).write_text(body)
    return root


def run(*modules):
    return subprocess.run(
        [str(SCRIPT), *map(str, modules)],
        capture_output=True,
        text=True,
        env={**os.environ, "GOFLAGS": "-mod=mod"},
    )


# The PR 151 break: a Unix-only syscall in a file without build tags.
UNTAGGED_FLOCK = """package crossvet

import "syscall"

func Lock(fd int) error { return syscall.Flock(fd, syscall.LOCK_EX) }
"""


class Script(unittest.TestCase):
    def test_a_unix_only_call_in_an_untagged_file_fails_on_windows(self):
        with tempfile.TemporaryDirectory() as d:
            mod = make_module(d, {"lock.go": UNTAGGED_FLOCK})
            r = run(mod)
        self.assertNotEqual(r.returncode, 0, r.stdout + r.stderr)
        out = r.stdout + r.stderr
        self.assertIn("Flock", out)
        self.assertIn("FAIL GOOS=windows", out)
        # Flock exists on darwin: only the OS that breaks is reported.
        self.assertNotIn("FAIL GOOS=darwin", out)

    def test_the_same_call_behind_build_constraints_passes(self):
        with tempfile.TemporaryDirectory() as d:
            mod = make_module(
                d,
                {
                    "lock_unix.go": "//go:build unix\n\n" + UNTAGGED_FLOCK,
                    "lock_windows.go": "package crossvet\n\nfunc Lock(fd int) error { return nil }\n",
                },
            )
            r = run(mod)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_every_os_and_module_is_vetted_after_a_failure(self):
        # A symbol that only exists on linux breaks both windows and darwin, in both modules.
        files = {
            "only_linux.go": "package crossvet\n\nfunc onlyLinux() {}\n",
            "use.go": "package crossvet\n\nfunc Use() { onlyLinux() }\n",
        }
        with tempfile.TemporaryDirectory() as a, tempfile.TemporaryDirectory() as b:
            r = run(make_module(a, files), make_module(b, files))
        out = r.stdout + r.stderr
        self.assertNotEqual(r.returncode, 0, out)
        self.assertEqual(len(re.findall(r"FAIL GOOS=windows", out)), 2, out)
        self.assertEqual(len(re.findall(r"FAIL GOOS=darwin", out)), 2, out)

    def test_defaults_to_both_go_modules_of_the_repo(self):
        text = SCRIPT.read_text()
        self.assertIn("conformance", text)
        self.assertIn("upstream/chisel", text)


class Ci(unittest.TestCase):
    def test_the_gating_conformance_unit_job_runs_it(self):
        unit = re.search(r"^  unit:\n(?:(?:    .*)?\n)*", CONFORMANCE_CI.read_text(), re.M).group(0)
        self.assertIn("run: scripts/cross-vet", unit)


if __name__ == "__main__":
    unittest.main()
