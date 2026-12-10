"""Guards for the security of .github/workflows (bead crs-wwxa.3).

- Every third-party action is pinned by its full commit SHA, with the version in a comment, so a
  moved tag cannot change what CI runs (Dependabot's github-actions ecosystem keeps them current).
- Every workflow sets `permissions:` at the top (read-only), and widens them per job only.
- No `dtolnay/rust-toolchain`: it has no release tags and regenerates its `stable` and `nightly`
  branches, which orphans any commit we pin (zizmor impostor-commit, crs-bxkx). Toolchains are
  installed with the runner's own rustup in a `run:` step.
- No `pull_request_target` (it runs with secrets, so it must never meet a PR's code).
- Checkouts do not persist the token, unless the job pushes (the allowlist below).
- A workflow a version-tag push starts restores no cache unless each cache step carries its own
  `zizmor: ignore[cache-poisoning]` with the reason (a cache a tag run restores could be one a pull
  request poisoned, and a release-like run would use it), and only the release and the benchmark
  workflows have a tag trigger (crs-n0pf: the benchmark stays out of nightly.yml for this).
- No untrusted context (`github.event.*`, `github.head_ref`, `inputs.*`) is interpolated into a
  `run:` script: it goes through `env:`.

Parsed as text, like the other workflow guards.
"""

import re
import unittest

from workflow_jobs import all_workflows, jobs, top
from workflow_steps import run_blocks, steps

# Jobs that push with the checkout's token, so their checkout keeps it: (workflow, job).
PUSHING = {("bench.yml", "record")}
PINNED = re.compile(r"^[\w.-]+/[\w./-]+@[0-9a-f]{40}$")
UNTRUSTED = re.compile(r"\$\{\{[^}]*\b(?:github\.event\.|github\.head_ref|inputs\.)")
FLOATING_MAJOR = re.compile(r"^v?\d+$")
USES = re.compile(r"(?m)^ *(?:- )?uses: *(\S+)(?: *#(.*))?$")


def workflows():
    return {p.name: p.read_text() for p in all_workflows()}


def pins():
    """Every `uses:` in every workflow as (file, ref, comment), local `./` actions left out."""
    return [
        (name, ref, (comment or "").strip())
        for name, text in workflows().items()
        for ref, comment in USES.findall(text)
        if not ref.startswith("./")
    ]


TAG_TRIGGERED = {"release.yml", "bench.yml"}
# A step that restores a cache: rust-cache, actions/cache, or setup-go (which caches by default).
CACHING = re.compile(r"(?m)^ *(?:- )?uses: *(?:Swatinem/rust-cache|actions/cache|actions/setup-go)@.*$")
IGNORED = re.compile(r"zizmor: ignore\[cache-poisoning\] \S")


def starts_on_a_tag(text):
    return re.search(r"(?m)^  push:\n(?:    .*\n|  #.*\n)*?    tags:", top(text)) is not None


class WorkflowSecurity(unittest.TestCase):
    def test_only_the_release_and_bench_workflows_start_on_a_tag(self):
        found = {n for n, t in workflows().items() if starts_on_a_tag(t)}
        self.assertEqual(found, TAG_TRIGGERED)

    def test_a_cache_in_a_tag_triggered_workflow_says_why_it_is_safe(self):
        bad = []
        for name, text in workflows().items():
            if starts_on_a_tag(text):
                bad += [f"{name}: {line.strip()}" for line in CACHING.findall(text) if not IGNORED.search(line)]
        self.assertEqual(bad, [], "no cache in a job a tag can start, or a narrow ignore with its reason")

    def test_every_action_is_pinned_by_full_sha_with_its_version_in_a_comment(self):
        bad = [
            f"{name}: {ref}{' # ' + comment if comment else ''}"
            for name, ref, comment in pins()
            if not PINNED.match(ref) or not comment
        ]
        self.assertEqual(bad, [], "pin each by SHA with `# vX` after it")

    def test_no_pin_comment_is_a_floating_major_version(self):
        # A floating tag (`# v2`) moves, and zizmor's ref-version-mismatch then fails every PR.
        bad = [f"{name}: {ref} # {comment}" for name, ref, comment in pins() if FLOATING_MAJOR.match(comment)]
        self.assertEqual(bad, [], "name the exact tag the SHA points to (`# v2.90.16`), not a major")

    def test_no_workflow_uses_the_dtolnay_toolchain_action(self):
        found = [f"{name}: {ref}" for name, ref, _ in pins() if ref.startswith("dtolnay/rust-toolchain@")]
        self.assertEqual(found, [], "use `run: rustup toolchain install ... && rustup default ...`")

    def test_every_workflow_sets_permissions_at_the_top(self):
        missing = [n for n, t in workflows().items() if not re.search(r"(?m)^permissions:", top(t))]
        self.assertEqual(missing, [])

    def test_no_workflow_uses_pull_request_target(self):
        found = [n for n, t in workflows().items() if "pull_request_target" in t]
        self.assertEqual(found, [])

    def test_checkouts_do_not_persist_credentials_unless_the_job_pushes(self):
        bad = []
        for name, text in workflows().items():
            for job_id, job_text in jobs(text).items():
                if (name, job_id) in PUSHING:
                    continue
                for step in steps(job_text):
                    if re.search(r"uses: *actions/checkout@", step) and "persist-credentials: false" not in step:
                        bad.append(f"{name}: {job_id}")
        self.assertEqual(bad, [])

    def test_untrusted_context_is_not_interpolated_into_run_scripts(self):
        bad = []
        for name, text in workflows().items():
            for block in run_blocks(text):
                if UNTRUSTED.search(block):
                    bad.append(f"{name}: {block.strip().splitlines()[0][:60]}")
        self.assertEqual(bad, [], "pass it through env: and quote the variable")


if __name__ == "__main__":
    unittest.main()
