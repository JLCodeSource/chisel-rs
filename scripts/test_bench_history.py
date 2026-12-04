"""Tests for scripts/bench-history (bead pf-rbf) and the Bench workflow job that records runs.

`append` adds one Bench run (its bench.json plus the run that produced it, the shape of
docs/bench/latest.json) as a line of history.jsonl on the bench-results branch; `trend` turns that
history into median-ratio-over-go-go tables, run by run. The script is driven black-box over a
fixture history in a temp directory.
"""

import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "bench-history"
WORKFLOW = ROOT / ".github" / "workflows" / "bench.yml"


def summary(median):
    return {"n": 7, "median": median, "p95": median, "min": median, "max": median}


def bench(throughput, connect):
    """A two-metric bench.json: go-go throughput 100 MB/s and connect 5 ms are the baseline."""
    return {
        "meta": {"time": "2026-12-01T03:17:00Z", "iterations": 7, "quick": False},
        "metrics": [
            {
                "name": "throughput_100MB_MBps",
                "unit": "MB/s",
                "higher_better": True,
                "combos": {
                    "go-go": summary(100.0),
                    "rust-go": summary(throughput["rust-go"]),
                    "go-rust": summary(throughput["go-rust"]),
                    "rust-rust": summary(throughput["rust-rust"]),
                },
            },
            {
                "name": "connect_ms",
                "unit": "ms",
                "higher_better": False,
                "combos": {
                    "go-go": summary(5.0),
                    "rust-go": summary(connect["rust-go"]),
                    "go-rust": summary(connect["go-rust"]),
                    "rust-rust": summary(connect["rust-rust"]),
                },
            },
        ],
    }


def run(*args):
    return subprocess.run([sys.executable, str(SCRIPT), *map(str, args)],
                          capture_output=True, text=True)


class Fixture(unittest.TestCase):
    """A history built with `append` from three runs: v0.1.0, a weekly run, a manual run."""

    RUNS = [
        ("101", "a" * 40, "push", "v0.1.0", "2026-11-03",
         bench({"rust-go": 120, "go-rust": 100, "rust-rust": 150},
               {"rust-go": 3.0, "go-rust": 5.0, "rust-rust": 2.5})),
        ("102", "b" * 40, "schedule", "main", "2026-11-10",
         bench({"rust-go": 120, "go-rust": 95, "rust-rust": 160},
               {"rust-go": 3.0, "go-rust": 5.5, "rust-rust": 2.5})),
        ("103", "c" * 40, "workflow_dispatch", "main", "2026-11-17",
         bench({"rust-go": 120, "go-rust": 60, "rust-rust": 170},
               {"rust-go": 3.0, "go-rust": 7.5, "rust-rust": 2.0})),
    ]

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = Path(self.tmp.name)
        self.history = self.dir / "history.jsonl"
        for run_id, sha, event, ref, date, data in self.RUNS:
            self.append(run_id, sha, event, ref, date, data)

    def append(self, run_id, sha, event, ref, date, data):
        report = self.dir / f"bench-{run_id}.json"
        report.write_text(json.dumps(data))
        r = run("append", "--history", self.history, "--bench", report, "--id", run_id,
                "--sha", sha, "--event", event, "--branch", ref, "--date", date)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r


class Append(Fixture):
    def test_one_line_per_run_shaped_like_latest_json(self):
        lines = self.history.read_text().splitlines()
        self.assertEqual(len(lines), 3)
        first = json.loads(lines[0])
        self.assertEqual(first["run"], {"id": "101", "sha": "a" * 40, "event": "push",
                                        "branch": "v0.1.0", "date": "2026-11-03"})
        self.assertEqual(first["metrics"][0]["name"], "throughput_100MB_MBps")
        self.assertEqual(first["meta"]["iterations"], 7)

    def test_rerecording_a_run_is_a_no_op(self):
        before = self.history.read_text()
        r = self.append(*self.RUNS[1])
        self.assertIn("already recorded", r.stdout)
        self.assertEqual(self.history.read_text(), before)

    def test_creates_the_history(self):
        fresh = self.dir / "new" / "history.jsonl"
        report = self.dir / "bench-101.json"
        r = run("append", "--history", fresh, "--bench", report, "--id", "9", "--sha", "d" * 40,
                "--event", "schedule", "--branch", "main", "--date", "2026-12-01")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(len(fresh.read_text().splitlines()), 1)


def table(out, title):
    """The rows of the markdown table under the `title` heading, as lists of cells."""
    section = out.split(f"### {title}\n\n", 1)[1].split("\n\n", 1)[0]
    return [[c.strip() for c in line.strip("|").split("|")] for line in section.splitlines()]


class Trend(Fixture):
    def setUp(self):
        super().setUp()
        r = run("trend", "--history", self.history)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.out = r.stdout

    def test_one_column_per_run_oldest_first(self):
        header = table(self.out, "rust-rust / go-go")[0]
        self.assertEqual(header[:2], ["Metric", "Better"])
        self.assertEqual(header[2:], ["2026-11-03 v0.1.0", "2026-11-10 main", "2026-11-17 main"])
        self.assertIn("[101](https://github.com/JLCodeSource/chisel-rs/actions/runs/101)", self.out)

    def test_cells_are_median_ratios_over_go_go(self):
        rows = {r[0]: r[2:] for r in table(self.out, "rust-rust / go-go")[2:]}
        self.assertEqual(rows["throughput_100MB_MBps"], ["1.50x", "1.60x", "1.70x"])
        self.assertEqual(rows["connect_ms"], ["0.50x", "0.50x", "0.40x"])
        parity = {r[0]: r[2:] for r in table(self.out, "go-rust / go-go")[2:]}
        self.assertEqual(parity["throughput_100MB_MBps"][:2], ["1.00x", "0.95x"])

    def test_a_move_worse_than_the_threshold_is_flagged(self):
        # go-rust throughput falls 0.95x -> 0.60x and connect time rises 1.10x -> 1.50x: both
        # worse by more than 25 % against the previous run. rust-rust only improves.
        parity = {r[0]: r[2:] for r in table(self.out, "go-rust / go-go")[2:]}
        self.assertEqual(parity["throughput_100MB_MBps"][2], "**0.60x** ⚠")
        self.assertEqual(parity["connect_ms"][2], "**1.50x** ⚠")
        self.assertNotIn("⚠", "".join(sum(table(self.out, "rust-rust / go-go"), [])))
        self.assertIn("2 regression(s) beyond 25%", self.out)

    def test_last_limits_the_columns(self):
        out = run("trend", "--history", self.history, "--last", 2).stdout
        self.assertEqual(table(out, "rust-rust / go-go")[0][2:], ["2026-11-10 main", "2026-11-17 main"])

    def test_threshold_zero_flags_nothing(self):
        out = run("trend", "--history", self.history, "--threshold", 0).stdout
        self.assertNotIn("⚠", out)

    def test_an_empty_history_says_so(self):
        empty = self.dir / "empty.jsonl"
        empty.write_text("")
        r = run("trend", "--history", empty)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("No Bench runs recorded yet", r.stdout)


class RecordJob(unittest.TestCase):
    """The Bench workflow appends every run on main or a v* tag to the bench-results branch."""

    def setUp(self):
        text = WORKFLOW.read_text()
        self.top = text[: text.index("\njobs:\n")]
        self.assertTrue("\n  record:\n" in text, "bench.yml has no `record` job")
        self.record = text[text.index("\n  record:\n"):]
        self.bench = text[text.index("\n  bench:\n"): text.index("\n  record:\n")]

    def test_only_the_record_job_can_write(self):
        self.assertRegex(self.top, r"(?m)^permissions:\n  contents: read$")
        self.assertNotIn("contents: write", self.bench)
        self.assertRegex(self.record, r"\n    permissions:\n      contents: write\n")

    def test_records_only_this_repo_on_main_or_a_tag(self):
        cond = re.search(r"\n    if: (.*)\n", self.record).group(1)
        self.assertIn("github.repository == 'JLCodeSource/chisel-rs'", cond)
        self.assertIn("github.ref == 'refs/heads/main'", cond)
        self.assertIn("startsWith(github.ref, 'refs/tags/v')", cond)
        self.assertIn("needs: bench", self.record)

    def test_pushes_only_the_bench_results_branch(self):
        pushes = re.findall(r"git push[^\n]*", self.record)
        self.assertTrue(pushes)
        for push in pushes:
            self.assertIn("HEAD:refs/heads/bench-results", push)
            self.assertNotRegex(push, r"\bmain\b")

    def test_appends_with_the_script_and_shows_the_trend(self):
        self.assertIn("scripts/bench-history\" append", self.record)
        self.assertIn("scripts/bench-history\" trend", self.record)
        self.assertIn("GITHUB_STEP_SUMMARY", self.record)

    def test_runs_one_at_a_time(self):
        self.assertRegex(self.record, r"concurrency:\n\s+group: bench-results\n\s+cancel-in-progress: false")


def append_step_script():
    """The shell of the record job's "Append this run to history.jsonl" step, dedented."""
    text = WORKFLOW.read_text()
    step = text[text.index("- name: Append this run to history.jsonl"):]
    block = step[step.index("run: |\n") + len("run: |\n"):]
    lines = []
    for line in block.splitlines():
        if line.strip() and not line.startswith(" " * 10):
            break
        lines.append(line[10:])
    return "\n".join(lines) + "\n"


class RecordStep(unittest.TestCase):
    """Runs the record step's own shell against a local origin, as the Actions runner would."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = Path(self.tmp.name)
        self.origin = self.dir / "origin.git"
        self.checkout = self.dir / "checkout"
        self.summary = self.dir / "summary.md"
        self.env = {
            "PATH": os.environ["PATH"],
            "HOME": str(self.dir),
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.invalid",
            "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.invalid",
        }
        self.git("init", "-q", "--bare", "-b", "main", self.origin)
        self.git("init", "-q", "-b", "main", self.checkout)
        # A checkout of main has files, so an orphan branch starts with all of them staged.
        (self.checkout / "README.md").write_text("main\n")
        (self.checkout / "src").mkdir()
        (self.checkout / "src" / "lib.rs").write_text("// main\n")
        self.git("-C", self.checkout, "add", ".")
        self.git("-C", self.checkout, "commit", "-qm", "main")
        self.git("-C", self.checkout, "remote", "add", "origin", self.origin)
        self.git("-C", self.checkout, "push", "-q", "origin", "main")

    def git(self, *args):
        r = subprocess.run(["git", *map(str, args)], capture_output=True, text=True, env=self.env)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def record(self, run_id):
        # Every job gets a fresh runner, so each run has its own RUNNER_TEMP.
        runner_temp = self.dir / f"runner-{run_id}"
        (runner_temp / "results").mkdir(parents=True)
        (runner_temp / "results" / "bench.json").write_text(json.dumps(
            bench({"rust-go": 120, "go-rust": 100, "rust-rust": 150},
                  {"rust-go": 3.0, "go-rust": 5.0, "rust-rust": 2.5})))
        env = dict(self.env, RUNNER_TEMP=str(runner_temp), GITHUB_WORKSPACE=str(ROOT),
                   GITHUB_STEP_SUMMARY=str(self.summary), RUN_ID=run_id, SHA="d" * 40,
                   EVENT="workflow_dispatch", REF_NAME="main")
        # GitHub runs `run:` steps with `bash --noprofile --norc -eo pipefail {0}`.
        return subprocess.run(["bash", "--noprofile", "--norc", "-eo", "pipefail", "-c",
                               append_step_script()],
                              cwd=self.checkout, capture_output=True, text=True, env=env)

    def history(self):
        return self.git("--git-dir", self.origin, "show", "bench-results:history.jsonl")

    def test_first_run_creates_bench_results_holding_only_the_history(self):
        r = self.record("201")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        files = self.git("--git-dir", self.origin, "ls-tree", "-r", "--name-only", "bench-results")
        self.assertEqual(files.split(), ["history.jsonl"])
        self.assertEqual([json.loads(line)["run"]["id"] for line in self.history().splitlines()],
                         ["201"])
        self.assertIn("rust-rust / go-go", self.summary.read_text())

    def test_a_later_run_appends_to_the_existing_branch(self):
        self.assertEqual(self.record("201").returncode, 0)
        r = self.record("202")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual([json.loads(line)["run"]["id"] for line in self.history().splitlines()],
                         ["201", "202"])


if __name__ == "__main__":
    unittest.main()
