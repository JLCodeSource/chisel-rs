"""Black-box tests for scripts/readme-perf.

Each test builds a throwaway tree (docs/bench/latest.json, README.md, docs/perf.md) and runs the
script over it with --root. --import is driven through a fake `gh` on PATH.
"""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "readme-perf"
START = "<!-- PERF:START -->"
END = "<!-- PERF:END -->"
RUN = "46804292139"


def summary(median, p95=None, lo=None, hi=None):
    return {"n": 7, "median": median, "p95": p95 or median, "min": lo or median, "max": hi or median}


def bench():
    """A two-metric Bench report shaped like conformance/cmd/bench's bench.json."""
    return {
        "meta": {"time": "2026-12-02T03:42:04Z", "iterations": 7, "quick": False},
        "metrics": [
            {
                "name": "connect_ms",
                "unit": "ms",
                "higher_better": False,
                "combos": {
                    "go-go": summary(4.949, 5.205),
                    "rust-go": summary(2.752, 2.7954563),
                    "go-rust": summary(5.466, 5.578, 5.311, 5.607),
                    "rust-rust": summary(2.664, 2.724),
                },
            },
            {
                "name": "throughput_1MB_MBps",
                "unit": "MB/s",
                "higher_better": True,
                "combos": {
                    "go-go": summary(332.0, 346.0),
                    "rust-go": summary(676.0, 821.0),
                    "go-rust": summary(328.0, 342.0, 292.0, 345.0),
                    "rust-rust": summary(613.0, 697.0),
                },
            },
        ],
    }


def latest(**run):
    data = bench()
    data["run"] = {"id": RUN, "sha": "fd344590f71799e1a4744683905564c5f1ccc0de", "event": "workflow_dispatch",
                   "branch": "main", "date": "2026-12-02", **run}
    return data


def tree(root, data=None):
    (root / "docs" / "bench").mkdir(parents=True)
    (root / "docs" / "bench" / "latest.json").write_text(json.dumps(data or latest()))
    (root / "README.md").write_text(f"# t\n\n### Performance\n\n{START}\nold\n{END}\n\n## Install\n")
    (root / "docs" / "perf.md").write_text(f"# Perf\n\n## Results\n\n{START}\nold\n{END}\n\ntail\n")


def run(root, *args, env=None):
    return subprocess.run(
        [sys.executable, str(SCRIPT), "--root", str(root), *args],
        capture_output=True,
        text=True,
        env=env,
    )


class ReadmePerf(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.addCleanup(self._tmp.cleanup)

    def read(self, name):
        return (self.root / name).read_text()

    def test_readme_table_has_all_four_combos_better_column_and_both_ratios(self):
        tree(self.root)
        self.assertEqual(run(self.root, "--write").returncode, 0)
        text = self.read("README.md")
        self.assertIn("| Metric | Better | go-go | rust-go | go-rust | rust-rust | rust-rust / go-go | go-rust / go-go |", text)
        self.assertIn("| Connect time (ms) | ↓ lower | 4.95 | 2.75 | 5.47 | 2.66 | 0.54x | 1.10x |", text)
        self.assertIn("| Throughput, 1 MB (MB/s) | ↑ higher | 332 | 676 | 328 | 613 | 1.85x | 0.99x |", text)
        self.assertNotIn("old", text)
        self.assertTrue(text.startswith("# t\n"))
        self.assertTrue(text.endswith("## Install\n"))

    def test_readme_keeps_run_link_caveat_perf_link_and_reading_notes(self):
        tree(self.root)
        run(self.root, "--write")
        text = self.read("README.md")
        self.assertIn(f"[run {RUN}](https://github.com/JLCodeSource/chisel-rs/actions/runs/{RUN})", text)
        self.assertIn("`fd34459`", text)
        self.assertIn("**Indicative only**", text)
        self.assertIn("shared hosted runner", text)
        self.assertIn("[docs/perf.md](docs/perf.md)", text)
        self.assertIn("written client-server", text)
        # The headline sentence is derived from the data: throughput ratios of each pairing.
        self.assertIn("rust-rust moves 1.85x go-go's throughput", text)
        self.assertIn("go-rust reaches 0.99x", text)

    def test_the_pages_name_the_bench_job_of_nightly_yml_not_a_workflow_of_its_own(self):
        # The bench folded into nightly.yml (crs-n0pf); bench.yml no longer exists.
        tree(self.root)
        run(self.root, "--write")
        self.assertIn("(.github/workflows/nightly.yml)", self.read("README.md"))
        self.assertIn("(../.github/workflows/nightly.yml)", self.read("docs/perf.md"))
        for name in ("README.md", "docs/perf.md"):
            self.assertNotIn("bench.yml", self.read(name), name)

    def test_perf_page_has_median_p95_cells_and_the_go_rust_range(self):
        tree(self.root)
        run(self.root, "--write")
        text = self.read("docs/perf.md")
        self.assertIn(f"[Run {RUN}](https://github.com/JLCodeSource/chisel-rs/actions/runs/{RUN})", text)
        self.assertIn("| connect_ms | ms | ↓ lower | 4.95 (5.21) | 2.75 (2.80) | 5.47 (5.58) | 2.66 (2.72) | 0.54x | 1.10x |", text)
        self.assertIn("| throughput_1MB_MBps | 0.99 (0.88-1.04) |", text)
        self.assertTrue(text.endswith("tail\n"))

    def test_check_passes_when_fresh_and_fails_when_stale(self):
        tree(self.root)
        self.assertEqual(run(self.root, "--check").returncode, 1)
        run(self.root, "--write")
        self.assertEqual(run(self.root, "--check").returncode, 0)
        (self.root / "docs" / "bench" / "latest.json").write_text(json.dumps(latest(id="1")))
        stale = run(self.root, "--check")
        self.assertEqual(stale.returncode, 1)
        self.assertIn("readme-perf --write", stale.stderr)

    def test_check_catches_a_stale_perf_page_alone(self):
        tree(self.root)
        run(self.root, "--write")
        perf = self.root / "docs" / "perf.md"
        perf.write_text(perf.read_text().replace("0.54x", "0.55x"))
        self.assertEqual(run(self.root, "--check").returncode, 1)

    def test_missing_markers_is_an_error(self):
        tree(self.root)
        (self.root / "docs" / "perf.md").write_text("# no markers\n")
        self.assertEqual(run(self.root, "--write").returncode, 2)

    def test_import_records_the_bench_report_with_its_run(self):
        tree(self.root)
        bindir = self.root / "bin"
        bindir.mkdir()
        report = self.root / "bench.json"
        report.write_text(json.dumps(bench()))
        # A fake gh: `run view` prints the run's metadata, `run download` drops bench.json in -D.
        gh = bindir / "gh"
        gh.write_text(
            "#!/bin/sh\n"
            'case "$2" in\n'
            "  view) echo '{\"headSha\":\"abc1234def\",\"event\":\"schedule\",\"headBranch\":\"main\","
            "\"createdAt\":\"2026-12-03T03:17:00Z\"}' ;;\n"
            f'  download) while [ "$1" != -D ]; do shift; done; cp {report} "$2/bench.json" ;;\n'
            "esac\n"
        )
        gh.chmod(0o755)
        env = {**os.environ, "PATH": f"{bindir}{os.pathsep}{os.environ['PATH']}"}
        result = run(self.root, "--import", "999", env=env)
        self.assertEqual(result.returncode, 0, result.stderr)
        data = json.loads(self.read("docs/bench/latest.json"))
        self.assertEqual(data["run"], {"id": "999", "sha": "abc1234def", "event": "schedule",
                                       "branch": "main", "date": "2026-12-03"})
        self.assertEqual(data["metrics"], bench()["metrics"])


if __name__ == "__main__":
    unittest.main()
