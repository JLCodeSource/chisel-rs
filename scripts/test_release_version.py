"""Guards for scripts/release-version (crs-4l3d): between releases `dev` may carry a
prerelease such as 0.5.0-dev; on main and for a tag the version is a plain X.Y.Z that
matches the newest CHANGELOG heading."""

import contextlib
import io
import tempfile
import unittest
from pathlib import Path

from script_module import load_script
from workflow_jobs import ROOT, job, workflow
from workflow_steps import steps

CHANGELOG = "# Changelog\n\n## [Unreleased]\n\n## [0.4.1] - 2026-12-11\n\n## [0.4.0]\n"


def release_version():
    return load_script(ROOT / "scripts" / "release-version")


class Problems(unittest.TestCase):
    def setUp(self):
        self.rv = release_version()

    def problems(self, version, releasing=False, changelog=CHANGELOG):
        return self.rv.problems(version, changelog, releasing)

    def test_the_released_version_passes_everywhere(self):
        for releasing in (False, True):
            self.assertEqual(self.problems("0.4.1", releasing), [])

    def test_dev_may_carry_a_prerelease_of_a_later_version(self):
        for version in ("0.5.0-dev", "0.4.2-dev", "1.0.0-rc.1"):
            self.assertEqual(self.problems(version), [], version)

    def test_a_release_refuses_a_prerelease(self):
        self.assertTrue(self.problems("0.5.0-dev", releasing=True))

    def test_a_prerelease_must_be_ahead_of_the_newest_release(self):
        for version in ("0.4.1-dev", "0.4.0-dev", "0.3.9-dev"):
            self.assertTrue(self.problems(version), version)

    def test_a_prerelease_needs_an_unreleased_section(self):
        self.assertTrue(self.problems("0.5.0-dev", changelog="## [0.4.1]\n"))

    def test_a_plain_version_must_match_the_newest_heading(self):
        for version in ("0.5.0", "0.4.0"):
            for releasing in (False, True):
                self.assertTrue(self.problems(version, releasing), version)

    def test_anything_else_is_refused(self):
        for version in ("0.5", "v0.5.0", "0.5.0-", "0.5.0+build", "0.5.0 dev"):
            self.assertTrue(self.problems(version), version)

    def test_a_changelog_without_a_release_is_refused(self):
        self.assertTrue(self.problems("0.4.1", changelog="## [Unreleased]\n"))


class Releasing(unittest.TestCase):
    def setUp(self):
        self.rv = release_version()

    def test_a_tag_main_and_pull_requests_into_main_are_releases(self):
        for env in (
            {"GITHUB_REF_TYPE": "tag", "GITHUB_REF": "refs/tags/v0.4.1"},
            {"GITHUB_REF": "refs/heads/main"},
            {"GITHUB_BASE_REF": "main", "GITHUB_REF": "refs/pull/1/merge"},
            {"GITHUB_REF": "refs/heads/gh-readonly-queue/main/pr-1-abc"},
        ):
            self.assertTrue(self.rv.releasing(env), env)

    def test_dev_topic_branches_and_a_local_run_are_not(self):
        for env in (
            {},
            {"GITHUB_REF": "refs/heads/dev", "GITHUB_BASE_REF": ""},
            {"GITHUB_BASE_REF": "dev", "GITHUB_REF": "refs/pull/1/merge"},
            {"GITHUB_REF": "refs/heads/bead/main-thing"},
            {"GITHUB_REF": "refs/heads/gh-readonly-queue/dev/pr-1-abc"},
        ):
            self.assertFalse(self.rv.releasing(env), env)


class CommandLine(unittest.TestCase):
    def run_main(self, tag, version):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "Cargo.toml").write_text(f'[workspace.package]\nversion = "{version}"\n')
            (root / "CHANGELOG.md").write_text(CHANGELOG)
            err = io.StringIO()
            with contextlib.redirect_stderr(err):
                code = release_version().main(["--tag", tag, "--root", tmp])
            return code, err.getvalue()

    def test_a_matching_tag_passes(self):
        self.assertEqual(self.run_main("v0.4.1", "0.4.1"), (0, ""))

    def test_a_tag_that_is_not_the_release_fails(self):
        for tag, version in (
            ("v0.4.1", "0.4.0"),  # not the workspace version
            ("v0.4.0", "0.4.0"),  # not the newest changelog section
            ("v0.5.0-dev", "0.5.0-dev"),
            ("v0.5.0", "0.5.0-dev"),
            ("0.4.1", "0.4.1"),
        ):
            code, err = self.run_main(tag, version)
            self.assertEqual(code, 1, (tag, version))
            self.assertIn("error:", err)


class ReleaseWorkflows(unittest.TestCase):
    def test_a_tag_is_checked_before_anything_is_built(self):
        text = job(workflow("release.yml"), "version")
        checked = [s for s in steps(text) if 'python3 scripts/release-version --tag "$GITHUB_REF_NAME"' in s]
        self.assertEqual(len(checked), 1, "the version job checks the tag")
        self.assertIn("actions/checkout@", text)

    def test_crates_are_never_published_from_a_prerelease_tag(self):
        publish = job(workflow("crates.yml"), "publish")
        self.assertIn(r'[[ "$TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]', publish)


if __name__ == "__main__":
    unittest.main()
