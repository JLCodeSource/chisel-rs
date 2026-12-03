"""Guards for the tag-triggered release pipeline (.github/workflows/release.yml) and the
per-OS Rust CI (.github/workflows/rust.yml).

The release builds the Rust `chisel` binary only. It must never publish as upstream (Docker
images, upstream credentials) and must only ever create a DRAFT release.
"""

import re
import unittest
from pathlib import Path

WORKFLOWS = Path(__file__).resolve().parent.parent / ".github" / "workflows"

# (cargo target, archive os_arch label)
TARGETS = {
    "x86_64-unknown-linux-gnu": "linux_x86_64",
    "aarch64-unknown-linux-gnu": "linux_aarch64",
    "x86_64-unknown-linux-musl": "linux_x86_64_musl",
    "aarch64-unknown-linux-musl": "linux_aarch64_musl",
    "x86_64-apple-darwin": "darwin_x86_64",
    "aarch64-apple-darwin": "darwin_aarch64",
    "x86_64-pc-windows-msvc": "windows_x86_64",
}


def read(name):
    return (WORKFLOWS / name).read_text()


JOB_KEY = re.compile(r"^  [\w-]+:\n", re.M)


def job(text, name):
    """The `name` job of a workflow, from its key to the next job key (or the end); None if absent."""
    jobs = text[text.index("\njobs:\n") :]
    start = re.search(rf"^  {re.escape(name)}:\n", jobs, re.M)
    if not start:
        return None
    rest = jobs[start.start() :]
    nxt = JOB_KEY.search(rest, 1)
    return rest[: nxt.start()] if nxt else rest


class ReleaseWorkflow(unittest.TestCase):
    def setUp(self):
        self.text = read("release.yml")

    def test_builds_exactly_the_promised_targets(self):
        targets = re.findall(r"^\s+- target: (\S+)", self.text, re.M)
        self.assertEqual(sorted(targets), sorted(TARGETS))

    def test_archive_labels(self):
        labels = re.findall(r"^\s+label: (\S+)", self.text, re.M)
        self.assertEqual(sorted(labels), sorted(TARGETS.values()))

    def test_archive_naming(self):
        self.assertIn("chisel-rs_${VERSION}_${{ matrix.label }}", self.text)
        self.assertIn(".tar.gz", self.text)
        self.assertIn(".zip", self.text)

    def test_archives_hold_binary_license_and_readme(self):
        for name in ("LICENSE", "README.md"):
            self.assertIn(name, self.text)

    def test_binary_reports_the_release_version(self):
        self.assertIn("CHISEL_BUILD_VERSION", self.text)

    def test_triggers_on_version_tags_and_manual_dry_run(self):
        self.assertRegex(self.text, r"tags:\s*\[\"v\*\"\]")
        self.assertIn("workflow_dispatch:", self.text)

    def test_release_is_a_draft_made_only_from_a_tag_push(self):
        self.assertIn("--draft", self.text)
        self.assertIn("startsWith(github.ref, 'refs/tags/v')", self.text)
        self.assertIn("github.event_name == 'push'", self.text)
        self.assertIn("SHA256SUMS", self.text)

    def test_write_permission_is_only_on_the_release_job(self):
        self.assertRegex(self.text, r"(?m)^permissions:\n  contents: read\n")
        self.assertEqual(self.text.count("contents: write"), 1)
        self.assertIn("contents: write", job(self.text, "release"))

    def test_never_runs_the_disabled_upstream_pipeline(self):
        lowered = self.text.lower()
        for forbidden in ("docker", "goreleaser", "jpillora", "ghcr.io"):
            self.assertNotIn(forbidden, lowered)


class NoUpstreamPublishing(unittest.TestCase):
    def test_no_disabled_jobs_left_in_any_workflow(self):
        for wf in sorted(WORKFLOWS.glob("*.yml")):
            text = wf.read_text()
            self.assertNotRegex(text, r"(?m)^\s+if: false", wf.name)
            self.assertNotIn("DOCKERHUB_TOKEN", text, wf.name)
            self.assertNotIn("goreleaser", text.lower(), wf.name)


class RustCiPerOs(unittest.TestCase):
    def test_builds_and_tests_on_windows_and_macos(self):
        text = read("rust.yml")
        self.assertIn("windows-latest", text)
        self.assertIn("macos-latest", text)


class RusshSuite(unittest.TestCase):
    """The vendored russh fork's own test suite runs in CI (crs-5yd), so the patches listed in
    vendor/russh/CHISEL_PATCHES.md stay covered. Its agent tests spawn ssh-agent
    (openssh-client), and tests/auth_agent_req_channel_reply.rs spawns /usr/sbin/sshd
    (openssh-server), so the job installs both."""

    def setUp(self):
        self.job = job(read("rust.yml"), "russh")
        self.assertIsNotNone(self.job, "rust.yml has no `russh` job")

    def test_installs_openssh_client(self):
        self.assertRegex(self.job, r"apt-get install\b.*\bopenssh-client\b")

    def test_installs_openssh_server_for_sshd(self):
        self.assertRegex(self.job, r"apt-get install\b.*\bopenssh-server\b")

    def test_runs_the_russh_suite_in_its_own_directory(self):
        self.assertRegex(
            self.job,
            r"- run: cargo test --no-fail-fast\n\s+working-directory: vendor/russh\n",
        )

    def test_caches_the_russh_target_dir(self):
        self.assertRegex(self.job, r"Swatinem/rust-cache@\S+\n\s+with:\n\s+workspaces: vendor/russh")


if __name__ == "__main__":
    unittest.main()
