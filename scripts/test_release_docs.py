"""Guards for the v0.1.0 release documents: version, changelog, README and perf page."""

import json
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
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


if __name__ == "__main__":
    unittest.main()
