"""Always-running gate jobs, so path-filtered workflows can be required checks (bead crs-rgax).

A ruleset can require only a check that starts on every pull request: a required check that never
starts blocks the merge for good. So each path-filtered workflow:

- has no `paths:` / `paths-ignore:` on its pull_request trigger (that stops the whole workflow);
- filters in a `changes` job instead (`scripts/ci-gate changes`), which every real job waits on,
  directly (with `needs.changes.outputs.run == 'true'` in its `if:`) or through another job;
- ends with a `gate` job (`if: always()`, since a skipped job counts as passing) that needs every
  real job and fails if one of them failed or was cancelled (`scripts/ci-gate verdict`).

Pushes keep their workflow-level filters: no ruleset requires a check on a push.
docs/orchestration.md ("Branch protection") lists every gate as a required check.
"""

import io
import json
import re
import unittest
from contextlib import redirect_stdout

from script_module import load_script
from workflow_jobs import ROOT, condition, gate_problems, jobs, needs, top, workflow

SCRIPT = ROOT / "scripts" / "ci-gate"
ORCHESTRATION = ROOT / "docs" / "orchestration.md"

# Workflow -> its gate job's name (the check a ruleset requires).
GATES = {
    "ci.yml": "CI gate",
    "conformance.yml": "Conformance gate",
    "crates.yml": "Crates gate",
    "fuzz.yml": "Fuzz gate",
    "rust.yml": "Rust gate",
    "semver.yml": "Semver gate",
}
# Real jobs the gate deliberately does not wait for, and why.
NOT_GATED = {
    # The coverage report is advisory and slow; the gate never waits for it (pf-wrt).
    "conformance.yml": {"coverage"},
    # Publishing runs only for a release or by hand, never on a pull request.
    "crates.yml": {"publish"},
}
# Real jobs that are not path-filtered.
UNFILTERED = {"crates.yml": {"publish"}}
FILTERED_IF = "needs.changes.outputs.run == 'true'"
STATUS_FUNCTIONS = re.compile(r"always\(\)|cancelled\(\)|failure\(\)|success\(\)")

_script = []


def script():
    """scripts/ci-gate as a module, loaded on first use."""
    if not _script:
        _script.append(load_script(SCRIPT))
    return _script[0]


class Workflows(unittest.TestCase):
    def each(self):
        """(workflow, gate name, text) for each gated workflow; callers open the subTest."""
        return [(name, check, workflow(name)) for name, check in GATES.items()]

    def test_pull_requests_always_start_the_workflow(self):
        for name, _, text in self.each():
            with self.subTest(workflow=name):
                m = re.search(r"(?ms)^  pull_request:\n(.*?)(?=^  \S|\Z)", top(text))
                self.assertIsNotNone(m, "no pull_request trigger")
                self.assertNotRegex(m.group(1), r"paths(-ignore)?:")

    def test_a_changes_job_filters_the_paths(self):
        for name, _, text in self.each():
            with self.subTest(workflow=name):
                changes = jobs(text).get("changes")
                self.assertIsNotNone(changes, "no `changes` job")
                self.assertEqual(needs(changes), [])
                self.assertIn("fetch-depth: 2", changes)
                self.assertIn("run: python3 scripts/ci-gate changes >> \"$GITHUB_OUTPUT\"", changes)
                self.assertIn("run: ${{ steps.filter.outputs.run }}", changes)
                self.assertRegex(changes, r"\n          PATHS(_IGNORE)?: '\[.+\]'\n")

    def test_every_real_job_waits_for_the_filter(self):
        for name, _, text in self.each():
            with self.subTest(workflow=name):
                all_jobs = jobs(text)
                real = set(all_jobs) - {"changes", "gate"} - UNFILTERED.get(name, set())

                def reaches_changes(job_id):
                    deps = needs(all_jobs[job_id])
                    return "changes" in deps or any(reaches_changes(d) for d in deps)

                for job_id in sorted(real):
                    with self.subTest(job=job_id):
                        body = all_jobs[job_id]
                        if "changes" in needs(body):
                            self.assertIn(FILTERED_IF, condition(body))
                        else:
                            self.assertTrue(reaches_changes(job_id), "not filtered")
                            # A status function would run it even when its filtered needs were skipped.
                            self.assertNotRegex(condition(body), STATUS_FUNCTIONS)

    def test_the_gate_needs_every_real_job(self):
        for name, check, text in self.each():
            with self.subTest(workflow=name):
                all_jobs = jobs(text)
                g = all_jobs.get("gate")
                self.assertIsNotNone(g, "no `gate` job")
                self.assertIn(f"    name: {check}\n", g)
                expected = set(all_jobs) - {"gate"} - NOT_GATED.get(name, set())
                self.assertEqual(sorted(needs(g)), sorted(expected))
                self.assertEqual(condition(g), "always()")
                self.assertIn("NEEDS: ${{ toJSON(needs) }}", g)
                self.assertIn("run: python3 scripts/ci-gate verdict", g)

    def test_checks_has_a_filtered_deny_with_its_own_gate(self):
        """checks.yml holds several workflows' jobs, so its filter and gate carry the `deny-` prefix."""
        text = workflow("checks.yml")
        self.assertEqual(gate_problems(text, ["deny-changes", "deny"], "deny-gate"), [])
        all_jobs = jobs(text)
        self.assertIn("fetch-depth: 2", all_jobs["deny-changes"])
        self.assertIn("scripts/ci-gate changes", all_jobs["deny-changes"])
        self.assertEqual(needs(all_jobs["deny"]), ["deny-changes"])
        self.assertIn("needs.deny-changes.outputs.run == 'true'", condition(all_jobs["deny"]))
        self.assertIn("    name: Deny gate\n", all_jobs["deny-gate"])

    def test_the_rulesets_require_every_gate(self):
        docs = ORCHESTRATION.read_text()
        section = docs[docs.index("## Branch protection") :]
        section = section[: section.index("\n## ", 1)]
        for check in GATES.values():
            with self.subTest(check=check):
                self.assertIn(f"`{check}`", section)


def run(argv, env):
    out = io.StringIO()
    with redirect_stdout(out):
        code = script().main(argv, env, changed_files=lambda: FILES)
    return code, out.getvalue()


FILES = ["docs/protocol.md", "crates/core/src/lib.rs"]


class Globs(unittest.TestCase):
    def test_github_filter_semantics(self):
        cases = [
            ("crates/**", "crates/core/src/lib.rs", True),
            ("crates/**", "fuzz/crates/x", False),
            ("Cargo.toml", "Cargo.toml", True),
            ("Cargo.toml", "crates/core/Cargo.toml", False),
            ("**/Cargo.toml", "Cargo.toml", True),
            ("**/Cargo.toml", "crates/core/Cargo.toml", True),
            ("**/*.md", "README.md", True),
            ("**/*.md", "docs/decisions/0004.md", True),
            ("**/*.md", "docs/x.mdx", False),
            ("*.md", "docs/x.md", False),
            ("docs/**", "docs/a/b.txt", True),
            (".github/workflows/rust.yml", ".github/workflows/rustxyml", False),
            ("fixtures/?.json", "fixtures/a.json", True),
            ("fixtures/?.json", "fixtures/ab.json", False),
        ]
        for pattern, path, expected in cases:
            with self.subTest(pattern=pattern, path=path):
                self.assertEqual(script().matches(pattern, path), expected)

    def test_patterns_it_cannot_read_are_refused(self):
        for pattern in ("!docs/**", "src/[ab].rs", "a+.txt"):
            with self.subTest(pattern=pattern), self.assertRaises(ValueError):
                script().matches(pattern, "x")


class Changes(unittest.TestCase):
    def test_anything_but_a_pull_request_runs(self):
        for event in ("push", "release", "schedule", "workflow_dispatch"):
            with self.subTest(event=event):
                self.assertEqual(run(["changes"], {"EVENT": event, "PATHS": '["nope/**"]'}),
                                 (0, "run=true\n"))

    def test_paths_run_when_any_file_matches(self):
        pr = {"EVENT": "pull_request"}
        self.assertEqual(run(["changes"], {**pr, "PATHS": '["crates/**"]'}), (0, "run=true\n"))
        self.assertEqual(run(["changes"], {**pr, "PATHS": '["fuzz/**", "Cargo.toml"]'}),
                         (0, "run=false\n"))

    def test_paths_ignore_runs_when_any_file_is_not_ignored(self):
        pr = {"EVENT": "pull_request"}
        self.assertEqual(run(["changes"], {**pr, "PATHS_IGNORE": '["docs/**"]'}),
                         (0, "run=true\n"))
        self.assertEqual(run(["changes"], {**pr, "PATHS_IGNORE": '["docs/**", "crates/**"]'}),
                         (0, "run=false\n"))

    def test_exactly_one_filter(self):
        pr = {"EVENT": "pull_request"}
        for env in (pr, {**pr, "PATHS": "[]", "PATHS_IGNORE": "[]"}):
            with self.subTest(env=env), self.assertRaises(SystemExit):
                run(["changes"], env)


class Verdict(unittest.TestCase):
    def verdict(self, **results):
        return run(["verdict"], {"NEEDS": json.dumps({k: {"result": v, "outputs": {}}
                                                       for k, v in results.items()})})

    def test_passes_when_every_job_passed_or_was_filtered_out(self):
        code, out = self.verdict(changes="success", rust="success", doc="skipped")
        self.assertEqual(code, 0)
        self.assertIn("doc: skipped", out)

    def test_fails_when_a_job_failed_or_was_cancelled(self):
        for result in ("failure", "cancelled"):
            with self.subTest(result=result):
                code, out = self.verdict(changes="success", rust=result, doc="success")
                self.assertEqual(code, 1)
                self.assertIn(f"::error::rust: {result}", out)

    def test_fails_on_no_results(self):
        self.assertEqual(run(["verdict"], {"NEEDS": "{}"})[0], 1)


if __name__ == "__main__":
    unittest.main()
