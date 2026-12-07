"""Guards for the release documents: version, changelog, README, perf page and the
publishing flow (crs-5vip)."""

import json
import re
import unittest

from workflow_jobs import ROOT

BENCH_RUN = "47231183573"
# The README and the perf page must cite the same Bench run.
RUN_LINK = f"actions/runs/{BENCH_RUN}"


def read(name):
    return (ROOT / name).read_text()


class ReleaseDocs(unittest.TestCase):
    def test_workspace_version_matches_the_newest_changelog_entry(self):
        cargo = re.search(r'(?m)^version = "([^"]+)"', read("Cargo.toml")).group(1)
        entries = re.findall(r"(?m)^## \[(\d+\.\d+\.\d+)\]", read("CHANGELOG.md"))
        self.assertTrue(entries, "CHANGELOG.md has no '## [x.y.z]' entry")
        if cargo != entries[0]:
            # Between releases `dev` carries the next version under `## [Unreleased]`: the
            # same major and a higher minor or patch than the newest released entry.
            self.assertIn("## [Unreleased]", read("CHANGELOG.md"))
            self.assertGreater(
                tuple(map(int, cargo.split("."))), tuple(map(int, entries[0].split(".")))
            )

    def test_internal_crate_pins_are_the_workspace_version(self):
        text = read("Cargo.toml")
        cargo = re.search(r'(?m)^version = "([^"]+)"', text).group(1)
        pins = re.findall(r'(?m)^chisel-\w+ = \{ package = "chisel-rs-\w+", version = "=([^"]+)"', text)
        self.assertEqual(len(pins), 4)
        self.assertEqual(set(pins), {cargo})

    def test_changelog_states_known_limits(self):
        text = read("CHANGELOG.md")
        self.assertIn("Known limits", text)
        self.assertIn("go-rust", text)

    def test_perf_page_has_the_bench_results(self):
        text = read("docs/perf.md")
        self.assertNotIn("None recorded yet", text)
        self.assertIn(RUN_LINK, text)
        self.assertIn("throughput_100MB_MBps", text)

    def test_readme_relative_links_resolve(self):
        text = read("README.md")
        for target in re.findall(r"\]\((?!https?:|#|mailto:)([^)#\s]+)", text):
            self.assertTrue((ROOT / target).exists(), f"README links to missing {target}")

    def test_readme_documents_installing_the_release_archives(self):
        text = read("README.md")
        for needle in ("chisel-rs_", "SHA256SUMS", "sha256sum -c", "releases"):
            self.assertIn(needle, text)

    def test_readme_summarises_performance_and_links_the_run(self):
        text = read("README.md")
        self.assertIn(RUN_LINK, text)
        self.assertNotIn("215 tests", text)

    def test_readme_shows_all_four_combos_from_the_recorded_bench_run(self):
        recorded = json.loads(read("docs/bench/latest.json"))
        self.assertEqual(recorded["run"]["id"], BENCH_RUN)
        self.assertIn("| Metric | Better | go-go | rust-go | go-rust | rust-rust |", read("README.md"))

    def test_readme_explains_how_to_verify_a_release(self):
        """crs-wwxa.14: checksums, build provenance attestations and the SBOM."""
        text = read("README.md")
        for needle in ("gh attestation verify", "--repo JLCodeSource/chisel-rs", "sbom.cdx.json", "SHA256SUMS"):
            self.assertIn(needle, text)

    def test_publishing_doc_says_the_release_workflow_makes_them_and_never_publishes(self):
        text = read("docs/publishing.md")
        for needle in ("SBOM", "attestation", "SHA256SUMS", "dry run", "draft"):
            self.assertIn(needle, text)


class PublishingTrigger(unittest.TestCase):
    """crs-5vip: v0.3.0's `release: published` run did start, and waited for approval."""

    def test_crates_workflow_still_starts_on_a_published_release(self):
        self.assertRegex(read(".github/workflows/crates.yml"), r"release:\n\s+types: \[published\]")

    def test_the_release_run_waits_for_the_crates_io_approval_and_both_docs_say_so(self):
        for name in ("docs/publishing.md", "docs/orchestration.md"):
            text = read(name).lower()
            for needle in ("waiting", "crates-io", "approve"):
                self.assertIn(needle, text, f"{name} does not mention {needle!r}")

    def test_publishing_doc_says_a_manual_run_leaves_the_waiting_run_to_cancel(self):
        text = read("docs/publishing.md").lower()
        self.assertIn("cancel", text)
        self.assertIn("workflow_dispatch", text)


class VpnHelperInstall(unittest.TestCase):
    """crs-lpu4: the helper ships in the Linux release archives."""

    def test_the_install_steps_start_from_the_release_archive_and_name_no_build_dir(self):
        text = read("docs/vpn-helper.md")
        install = text.split("## Install (Linux, systemd)")[1].split("\n## ")[0]
        self.assertIn("chisel-rs_", install)
        self.assertIn("SHA256SUMS", install)
        self.assertIn("chisel-tun-helper.service", install)
        # Building from source is the alternative, and says where cargo puts the binary.
        self.assertIn("cargo build --release -p chisel-rs-tun-helper", install)
        self.assertNotIn("install -m 0755 target/release/chisel-tun-helper", install)


def workspace_version():
    return re.search(r'(?m)^version = "([^"]+)"', read("Cargo.toml")).group(1)


def workspace_minor():
    return ".".join(workspace_version().split(".")[:2])


def release_section():
    """The changelog section of the workspace version."""
    return changelog_section(workspace_version())


def changelog_section(version):
    text = read("CHANGELOG.md")
    m = re.search(rf"(?ms)^## \[{re.escape(version)}\].*?(?=^## \[|\Z)", text)
    return m.group(0) if m else ""


class ReleaseNotes(unittest.TestCase):
    """The v0.3.0 release notes (crs-jx96): the section exists, is grouped, and links its PRs."""

    def test_the_changelog_has_a_section_for_the_workspace_version(self):
        version = workspace_version()
        entries = re.findall(r"(?m)^## \[(\d+\.\d+\.\d+)\]", read("CHANGELOG.md"))
        self.assertEqual(entries[0], version, "the newest changelog section is the workspace version")

    def test_nothing_waits_under_unreleased_once_the_section_exists(self):
        text = read("CHANGELOG.md")
        m = re.search(r"(?ms)^## \[Unreleased\](.*?)(?=^## \[)", text)
        body = m.group(1) if m else ""
        self.assertNotRegex(body, r"(?m)^- ", "entries under [Unreleased] belong in the release section")

    def test_the_section_is_grouped_and_names_the_features(self):
        section = release_section()
        self.assertGreaterEqual(len(re.findall(r"(?m)^### ", section)), 6)
        for needle in ("--control", "named pipe", "VPN", "TUN", "chain", "throttl", "SBOM", "deny"):
            self.assertIn(needle, section)

    def test_the_section_links_pull_requests_in_full(self):
        section = release_section()
        links = re.findall(r"\[#(\d+)\]\(https://github\.com/JLCodeSource/chisel-rs/pull/(\d+)\)", section)
        self.assertGreaterEqual(len(links), 40)
        self.assertTrue(all(a == b for a, b in links), "a link's text and number differ")
        self.assertNotRegex(re.sub(r"\[#\d+\]\([^)]*\)", "", section), r"#\d{3}\b")

    def test_the_readme_embedding_snippet_names_the_current_minor(self):
        minor = workspace_minor()
        self.assertIn(f'chisel-rs = {{ version = "{minor}"', read("README.md"))

    def test_the_security_policy_supports_the_current_minor(self):
        minor = workspace_minor()
        self.assertRegex(read("SECURITY.md"), rf"(?m)^\| {re.escape(minor)}\.x\s+\| yes \|")

    def test_no_shipped_feature_is_described_as_planned(self):
        self.assertNotIn("is planned", read("docs/vpn.md"))
        self.assertNotIn("implementation in progress", read("docs/decisions/0011-dynamic-mappings.md"))

    def test_the_readme_lists_the_extensions_that_shipped(self):
        section = read("README.md").split("### Extensions (chisel-rs only)")[1].split("\n## ")[0]
        for needle in ("--control", "named pipe", "reverse", "TUN", "deny"):
            self.assertIn(needle, section)

    def test_the_section_covers_the_late_prs_and_keeps_no_pending_list(self):
        """Release prep lists every PR that landed after the first draft (crs-jx96)."""
        section = release_section()
        self.assertNotIn("Pending when", section)
        for pr in (308, 313, 316, 317, 318, 320, 321, 322, 325, 327, 328):
            self.assertIn(f"/pull/{pr})", section, f"PR {pr} is missing from the release section")

    def test_the_tun_fd_flag_is_not_described_as_missing(self):
        self.assertNotIn("has no `--vpn-tun` flag", read("docs/vpn.md"))
        self.assertIn("--vpn-tun-fd", release_section())


if __name__ == "__main__":
    unittest.main()
