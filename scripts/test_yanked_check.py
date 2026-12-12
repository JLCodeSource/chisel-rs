"""Guards for scripts/yanked-check (bead crs-fxj): no lockfile pins a yanked crates.io version.

The crates.io index is faked here; CI runs the script itself against the real index.
"""

import io
import json
import re
import subprocess
import tempfile
import threading
import unittest
from collections import Counter
import urllib.error
from pathlib import Path

from script_module import load_script
from workflow_jobs import WORKFLOWS, job

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "yanked-check"
WORKFLOW = WORKFLOWS / "checks.yml"
SCHEDULED = WORKFLOWS / "nightly.yml"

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


yc = load_script(SCRIPT)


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


YANKED_PIN = {
    "pin-project-lite": index(("0.2.18", True)),
    "tokio": index(("1.48.0", False)),
}
OLDER_PIN = LOCK.replace("0.2.18", "0.2.17")


class AgainstTheBase(unittest.TestCase):
    """A pull request is failed only for yanks it brings (bead crs-rwx5): a crate yanked upstream
    sits in every open branch's lockfile, and one fix on dev should clear them all."""

    def run_main(self, base_lock, fetch=None):
        asked = []

        def read_base(ref, path):
            asked.append(ref)
            return base_lock

        with tempfile.TemporaryDirectory() as d:
            lock = Path(d) / "Cargo.lock"
            lock.write_text(LOCK)
            out = io.StringIO()
            status = yc.main(
                ["--base", "origin/dev", str(lock)],
                fetch=fetch or FakeIndex(YANKED_PIN),
                out=out,
                sleep=lambda s: None,
                read_base=read_base,
            )
        self.assertEqual(set(asked), {"origin/dev"})
        return status, out.getvalue()

    def test_a_yank_already_on_the_base_is_a_warning_naming_the_fix_on_dev(self):
        status, out = self.run_main(LOCK)
        self.assertEqual(status, 0, out)
        self.assertIn("warning", out.lower())
        self.assertIn("pin-project-lite 0.2.18 is yanked on crates.io", out)
        self.assertIn("already yanked on the base", out)
        self.assertIn("dev", out)

    def test_a_yanked_pin_the_pull_request_changes_to_fails(self):
        status, out = self.run_main(OLDER_PIN)
        self.assertEqual(status, 1, out)
        self.assertIn("pin-project-lite 0.2.18 is yanked on crates.io", out)
        self.assertNotIn("already yanked on the base", out)

    def test_a_lockfile_new_in_the_pull_request_is_all_added(self):
        status, out = self.run_main(None)
        self.assertEqual(status, 1, out)
        self.assertIn("pin-project-lite 0.2.18 is yanked on crates.io", out)

    def test_an_added_yank_still_fails_beside_a_base_one(self):
        both = {
            "pin-project-lite": index(("0.2.18", True)),
            "tokio": index(("1.48.0", True)),
        }
        status, out = self.run_main(LOCK.replace("1.48.0", "1.47.0"), fetch=FakeIndex(both))
        self.assertEqual(status, 1, out)
        self.assertIn("tokio 1.48.0 is yanked on crates.io", out)
        self.assertIn("already yanked on the base", out)

    def test_an_unreadable_base_is_an_error_not_a_pass(self):
        def no_base(ref, path):
            raise yc.BaseUnreadable(f"no such ref {ref}")

        with tempfile.TemporaryDirectory() as d:
            lock = Path(d) / "Cargo.lock"
            lock.write_text(LOCK)
            out = io.StringIO()
            status = yc.main(
                ["--base", "gone", str(lock)], fetch=FakeIndex(YANKED_PIN), out=out, read_base=no_base
            )
        self.assertEqual(status, 2)
        self.assertIn("no such ref gone", out.getvalue())

    def test_an_empty_base_stays_strict(self):
        # CI passes "" on a push and on the schedule, where a yank on dev must fail.
        with tempfile.TemporaryDirectory() as d:
            lock = Path(d) / "Cargo.lock"
            lock.write_text(LOCK)
            out = io.StringIO()
            status = yc.main(["--base", "", str(lock)], fetch=FakeIndex(YANKED_PIN), out=out)
        self.assertEqual(status, 1, out.getvalue())


class ReadBase(unittest.TestCase):
    """read_base_lockfile reads a lockfile as a git ref has it."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.repo = Path(self.dir.name)
        self.git("init", "-q", "-b", "dev")
        (self.repo / "Cargo.lock").write_text(LOCK)
        self.git("add", "Cargo.lock")
        self.git("-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-q", "-m", "x")

    def git(self, *args):
        subprocess.run(["git", "-C", str(self.repo), *args], check=True, capture_output=True)

    def test_reads_the_lockfile_at_the_ref(self):
        self.assertEqual(yc.read_base_lockfile("dev", "Cargo.lock", cwd=self.repo), LOCK)

    def test_a_lockfile_the_ref_lacks_is_none(self):
        self.assertIsNone(yc.read_base_lockfile("dev", "vendor/russh/Cargo.lock", cwd=self.repo))

    def test_an_unknown_ref_is_an_error(self):
        with self.assertRaises(yc.BaseUnreadable):
            yc.read_base_lockfile("nope", "Cargo.lock", cwd=self.repo)


class Wiring(unittest.TestCase):
    def yanked_step(self):
        step = WORKFLOW.read_text().split("No lockfile pins a yanked crates.io version", 1)[1]
        return step.split("      - name:", 1)[0]

    def test_ci_runs_the_check(self):
        self.assertIn("python3 scripts/yanked-check", WORKFLOW.read_text())

    def test_a_pull_request_and_the_merge_queue_compare_with_their_base(self):
        step = self.yanked_step()
        self.assertIn('--base "$BASE"', step)
        self.assertIn("github.event.pull_request.base.sha", step)
        self.assertIn("github.event.merge_group.base_sha", step)

    def test_a_push_stays_strict(self):
        # BASE is empty off a pull request and the merge queue.
        self.assertRegex(self.yanked_step(), r"BASE: \$\{\{[^}]*\|\| '' \}\}")

    def test_the_weekly_run_stays_strict(self):
        text = job(SCHEDULED.read_text(), "yanked-check")
        self.assertNotIn("--base", text)

    def test_user_agent_names_the_repo(self):
        self.assertIn("github.com/chisel-rs/chisel-rs", yc.USER_AGENT)


class Scheduled(unittest.TestCase):
    """A crate yanked between pushes shows up on its own, weekly (bead crs-wsf), instead of
    failing the next unrelated push."""

    def setUp(self):
        self.assertTrue(SCHEDULED.is_file(), "no .github/workflows/nightly.yml")
        self.whole = SCHEDULED.read_text()
        self.text = job(self.whole, "yanked-check")

    def test_runs_weekly(self):
        # The job names its own cron; the workflow lists it.
        cron = re.search(r"github.event.schedule == '([^']+)'", self.text)
        self.assertIsNotNone(cron, "the job names no schedule")
        self.assertIn(f'- cron: "{cron.group(1)}"', self.whole)
        minute, hour, day, month, weekday = cron.group(1).split()
        # Once a week: one fixed time on one day of the week.
        self.assertTrue(minute.isdigit() and hour.isdigit(), cron.group(1))
        self.assertEqual((day, month), ("*", "*"))
        self.assertRegex(weekday, r"^[0-6]$")

    def test_can_be_run_by_hand(self):
        self.assertIn("\n  workflow_dispatch:\n", self.whole)
        self.assertIn("inputs.job == 'yanked'", self.text)

    def test_runs_the_check_with_read_only_permissions(self):
        self.assertIn("run: python3 scripts/yanked-check", self.text)
        self.assertRegex(self.whole, r"(?m)^permissions:\n  contents: read$")
        self.assertNotIn(": write", self.text)


if __name__ == "__main__":
    unittest.main()
