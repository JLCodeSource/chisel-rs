"""Guards for scripts/yanked-check (bead crs-fxj): no lockfile pins a yanked crates.io version.

The crates.io index is faked here; CI runs the script itself against the real index.
"""

import importlib.machinery
import importlib.util
import io
import json
import re
import tempfile
import threading
import unittest
from collections import Counter
import urllib.error
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "yanked-check"
WORKFLOW = ROOT / ".github" / "workflows" / "commit-lint.yml"
SCHEDULED = ROOT / ".github" / "workflows" / "yanked-check.yml"

LOCK = """\
version = 4

[[package]]
name = "chisel-rs-core"
version = "0.1.0"

[[package]]
name = "pin-project-lite"
version = "0.2.18"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "tokio"
version = "1.48.0"
source = "sparse+https://index.crates.io/"

[[package]]
name = "forked"
version = "0.1.0"
source = "git+https://example.invalid/forked#abc"
"""


def load_script():
    loader = importlib.machinery.SourceFileLoader("yanked_check", str(SCRIPT))
    spec = importlib.util.spec_from_loader("yanked_check", loader)
    module = importlib.util.module_from_spec(spec)
    loader.exec_module(module)
    return module


yc = load_script()


def index(*versions):
    """A fake sparse-index file: (version, yanked) pairs."""
    return "\n".join(json.dumps({"name": "x", "vers": v, "yanked": y}) for v, y in versions) + "\n"


class FakeIndex:
    """A fake index: files by crate name. Given errors, it raises them in turn, per crate,
    before answering (a flaky registry). Thread-safe: find_yanked reads in parallel."""

    def __init__(self, files, *errors):
        self.files = files
        self.errors = errors
        self.asked = []
        self.lock = threading.Lock()

    @property
    def calls(self):
        """{crate name: how many times it was read}."""
        return dict(Counter(self.asked))

    def __call__(self, name):
        with self.lock:
            self.asked.append(name)
            n = self.asked.count(name)
        if n <= len(self.errors):
            raise self.errors[n - 1]
        return self.files[name]


class Lockfile(unittest.TestCase):
    def test_takes_only_crates_io_packages(self):
        with tempfile.TemporaryDirectory() as d:
            lock = Path(d) / "Cargo.lock"
            lock.write_text(LOCK)
            self.assertEqual(
                yc.locked_packages(lock),
                {("pin-project-lite", "0.2.18"), ("tokio", "1.48.0")},
            )


class IndexPath(unittest.TestCase):
    def test_follows_cargos_sparse_index_layout(self):
        self.assertEqual(yc.index_path("a"), "1/a")
        self.assertEqual(yc.index_path("cc"), "2/cc")
        self.assertEqual(yc.index_path("syn"), "3/s/syn")
        self.assertEqual(yc.index_path("Tokio"), "to/ki/tokio")
        self.assertEqual(yc.index_path("pin-project-lite"), "pi/n-/pin-project-lite")


class FindYanked(unittest.TestCase):
    def test_reports_a_yanked_pin_once_per_lockfile(self):
        fake = FakeIndex({
            "pin-project-lite": index(("0.2.17", False), ("0.2.18", True), ("0.2.19", False)),
            "tokio": index(("1.48.0", False)),
        })
        pins = {
            "Cargo.lock": {("pin-project-lite", "0.2.18"), ("tokio", "1.48.0")},
            "vendor/russh/Cargo.lock": {("pin-project-lite", "0.2.18")},
        }
        self.assertEqual(
            yc.find_yanked(pins, fake),
            [
                ("Cargo.lock", "pin-project-lite", "0.2.18"),
                ("vendor/russh/Cargo.lock", "pin-project-lite", "0.2.18"),
            ],
        )
        # One index read per crate name, however many lockfiles pin it.
        self.assertEqual(sorted(fake.asked), ["pin-project-lite", "tokio"])

    def test_a_newer_unyanked_pin_passes(self):
        fake = FakeIndex({"pin-project-lite": index(("0.2.18", True), ("0.2.19", False))})
        self.assertEqual(yc.find_yanked({"Cargo.lock": {("pin-project-lite", "0.2.19")}}, fake), [])


def http_error(code):
    return urllib.error.HTTPError("https://index.crates.io/x", code, "status", {}, None)


CLEAN = {
    "pin-project-lite": index(("0.2.18", False)),
    "tokio": index(("1.48.0", False)),
}


class Retry(unittest.TestCase):
    """A crates.io hiccup (bead crs-0te: one CI failure with no yanked pin) is retried with backoff."""

    def setUp(self):
        self.slept = []

    def test_a_network_error_is_retried_with_growing_backoff(self):
        fake = FakeIndex({"tokio": index(("1.48.0", False))}, urllib.error.URLError("reset"), TimeoutError("slow"))
        self.assertEqual(yc.fetch_with_retry(fake, "tokio", sleep=self.slept.append), index(("1.48.0", False)))
        self.assertEqual(fake.calls, {"tokio": 3})
        self.assertEqual(len(self.slept), 2)
        self.assertLess(self.slept[0], self.slept[1])

    def test_server_errors_and_rate_limits_are_retried(self):
        for code in (429, 500, 502, 503, 504):
            fake = FakeIndex({"tokio": "ok"}, http_error(code))
            self.assertEqual(yc.fetch_with_retry(fake, "tokio", sleep=self.slept.append), "ok", code)
            self.assertEqual(fake.calls, {"tokio": 2}, code)

    def test_a_missing_crate_is_not_retried(self):
        fake = FakeIndex({}, http_error(404))
        with self.assertRaises(urllib.error.HTTPError):
            yc.fetch_with_retry(fake, "nope", sleep=self.slept.append)
        self.assertEqual(fake.calls, {"nope": 1})
        self.assertEqual(self.slept, [])

    def test_gives_up_after_a_bounded_number_of_attempts(self):
        fake = FakeIndex({}, *[urllib.error.URLError("down")] * 100)
        with self.assertRaises(yc.RegistryUnreachable) as caught:
            yc.fetch_with_retry(fake, "tokio", sleep=self.slept.append)
        self.assertEqual(fake.calls, {"tokio": yc.ATTEMPTS})
        self.assertEqual(len(self.slept), yc.ATTEMPTS - 1)
        self.assertIn("tokio", str(caught.exception))
        self.assertIn("down", str(caught.exception))


class Main(unittest.TestCase):
    def run_main(self, fetch, lock_text=LOCK):
        with tempfile.TemporaryDirectory() as d:
            lock = Path(d) / "Cargo.lock"
            lock.write_text(lock_text)
            out = io.StringIO()
            status = yc.main([str(lock)], fetch=fetch, out=out, sleep=lambda s: None)
            return status, out.getvalue()

    def test_a_transient_error_then_a_clean_index_passes(self):
        status, out = self.run_main(FakeIndex(CLEAN, urllib.error.URLError("reset"), http_error(503)))
        self.assertEqual(status, 0, out)
        self.assertIn("No yanked versions", out)

    def test_a_registry_that_stays_down_fails_saying_so_not_as_a_yank(self):
        status, out = self.run_main(FakeIndex(CLEAN, *[urllib.error.URLError("down")] * 100))
        self.assertEqual(status, 2)
        self.assertIn("could not reach the crates.io registry", out)
        self.assertIn(f"after {yc.ATTEMPTS} attempts", out)
        self.assertIn("not a yanked pin", out)
        self.assertNotIn("is yanked on crates.io", out)

    def test_fails_naming_the_yanked_pin(self):
        status, out = self.run_main(FakeIndex({
            "pin-project-lite": index(("0.2.18", True)),
            "tokio": index(("1.48.0", False)),
        }))
        self.assertEqual(status, 1)
        self.assertIn("pin-project-lite 0.2.18 is yanked on crates.io", out)
        self.assertIn("cargo update -p", out)

    def test_passes_when_nothing_is_yanked(self):
        status, out = self.run_main(FakeIndex({
            "pin-project-lite": index(("0.2.18", False)),
            "tokio": index(("1.48.0", False)),
        }))
        self.assertEqual(status, 0)
        self.assertIn("2 distinct crates.io pins", out)

    def test_a_pin_shared_by_two_lockfiles_counts_once(self):
        fake = FakeIndex({
            "pin-project-lite": index(("0.2.18", False)),
            "tokio": index(("1.48.0", False)),
        })
        with tempfile.TemporaryDirectory() as d:
            for sub in ("a", "b"):
                (Path(d) / sub).mkdir()
                (Path(d) / sub / "Cargo.lock").write_text(LOCK)
            out = io.StringIO()
            status = yc.main([f"{d}/a/Cargo.lock", f"{d}/b/Cargo.lock"], fetch=fake, out=out)
        self.assertEqual(status, 0)
        self.assertIn("2 lockfile(s), 2 distinct crates.io pins", out.getvalue())

    def test_an_unreachable_index_is_an_error_not_a_pass(self):
        def down(name):
            raise urllib.error.URLError("offline")

        status, out = self.run_main(down)
        self.assertEqual(status, 2)
        self.assertIn("cannot read the crates.io index", out)

    def test_defaults_to_both_lockfiles(self):
        self.assertEqual(yc.LOCKFILES, ("Cargo.lock", "vendor/russh/Cargo.lock"))
        for lockfile in yc.LOCKFILES:
            self.assertTrue((ROOT / lockfile).is_file(), lockfile)


class Wiring(unittest.TestCase):
    def test_ci_runs_the_check(self):
        self.assertIn("python3 scripts/yanked-check", WORKFLOW.read_text())

    def test_user_agent_names_the_repo(self):
        self.assertIn("github.com/JLCodeSource/chisel-rs", yc.USER_AGENT)


class Scheduled(unittest.TestCase):
    """A crate yanked between pushes shows up on its own, weekly (bead crs-wsf), instead of
    failing the next unrelated push."""

    def setUp(self):
        self.assertTrue(SCHEDULED.is_file(), "no .github/workflows/yanked-check.yml")
        self.text = SCHEDULED.read_text()

    def test_runs_weekly(self):
        cron = re.search(r"\n  schedule:\n    - cron: [\"']([^\"']+)[\"'](?: #.*)?\n", self.text)
        self.assertIsNotNone(cron, "no schedule trigger")
        minute, hour, day, month, weekday = cron.group(1).split()
        # Once a week: one fixed time on one day of the week.
        self.assertTrue(minute.isdigit() and hour.isdigit(), cron.group(1))
        self.assertEqual((day, month), ("*", "*"))
        self.assertRegex(weekday, r"^[0-6]$")

    def test_can_be_run_by_hand(self):
        self.assertIn("\n  workflow_dispatch:\n", self.text)

    def test_runs_the_check_with_read_only_permissions(self):
        self.assertIn("run: python3 scripts/yanked-check", self.text)
        self.assertRegex(self.text, r"(?m)^permissions:\n  contents: read$")
        self.assertNotIn(": write", self.text)


if __name__ == "__main__":
    unittest.main()
