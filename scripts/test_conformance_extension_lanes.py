"""CI runs both extension lanes of decision 0005 next to the plain matrix (crs-10g.1).

- `EXTENDED=1` reruns the whole parity suite with every Rust binary in extension mode, against
  the same expectations: one job per combo, like the plain lane, each test twice (COUNT=2), its
  results uploaded under their own artifact prefix so the plain lane's download pattern never
  picks them up; the ratchet job gates them with `EXTENDED=1`.
- `EXT=1` runs the extension suite (`conformance/ext`) for all four combos in one job, which
  also gates it: it is small.
- The workflow's gate waits for both.
"""

import fnmatch
import re
import unittest

from workflow_jobs import WORKFLOWS, job, needs

CONFORMANCE_CI = WORKFLOWS / "conformance.yml"


class ExtensionLanes(unittest.TestCase):
    def setUp(self):
        self.text = CONFORMANCE_CI.read_text()

    def test_the_extended_lane_runs_each_combo_twice(self):
        combo = job(self.text, "extended-combo")
        self.assertIsNotNone(combo, "no `extended-combo` job in conformance.yml")
        self.assertEqual(needs(combo), ["build"])
        self.assertIn("combo: [go-go, rust-go, go-rust, rust-rust]", combo)
        for line in ("EXTENDED: 1", "COUNT: 2", "COMBO: ${{ matrix.combo }}", "go run ./cmd/matrix"):
            self.assertIn(line, combo)
        self.assertIn("name: conformance-extended-results-${{ matrix.combo }}", combo)
        self.assertIn("path: conformance/results/extended/${{ matrix.combo }}.json", combo)

    def test_the_ratchet_gates_the_extended_lane(self):
        ratchet = job(self.text, "ratchet")
        self.assertIn("extended-combo", needs(ratchet))
        self.assertIn("pattern: conformance-extended-results-*", ratchet)
        self.assertIn("path: conformance/results/extended", ratchet)
        gate = ratchet[ratchet.index("pattern: conformance-extended-results-*") :]
        self.assertIn("EXTENDED: 1", gate)
        self.assertIn("go run ./cmd/ratchet", gate)

    def test_the_plain_download_matches_only_the_plain_combo_uploads(self):
        # Checked against the workflow's own names, not literals: every artifact the file
        # uploads other than the plain combo results must miss the ratchet's download pattern.
        pattern = re.search(r"pattern: (conformance-results-\*)", job(self.text, "ratchet")).group(1)
        names = re.findall(r"(?m)^\s+name: ([\w-]+-results-.*)$", self.text)
        self.assertGreaterEqual(len(names), 3, names)
        for name in names:
            plain = name == "conformance-results-${{ matrix.combo }}"
            self.assertEqual(fnmatch.fnmatchcase(name, pattern), plain, name)

    def test_the_platform_lanes_upload_under_a_name_the_linux_download_misses(self):
        # The Linux ratchet downloads `conformance-results-*` with merge-multiple, so a macOS or
        # Windows artifact of that prefix would overwrite its go-go.json and fail the gate
        # (PR 338: tests that macOS skips showed as regressions in every Linux combo).
        platform = job(self.text, "platform")
        self.assertIsNotNone(platform, "no `platform` job in conformance.yml")
        self.assertIn("name: platform-results-${{ matrix.lane }}", platform)
        self.assertNotIn("name: conformance-results-", platform)

    def test_the_ext_lane_runs_and_gates_the_extension_suite(self):
        ext = job(self.text, "ext")
        self.assertIsNotNone(ext, "no `ext` job in conformance.yml")
        self.assertEqual(needs(ext), ["build"])
        for line in ("EXT: 1", "COUNT: 2", "go run ./cmd/matrix", "go run ./cmd/ratchet"):
            self.assertIn(line, ext)
        self.assertLess(ext.index("go run ./cmd/matrix"), ext.index("go run ./cmd/ratchet"))

    def test_the_gate_waits_for_both_lanes(self):
        gate = needs(job(self.text, "gate"))
        self.assertIn("extended-combo", gate)
        self.assertIn("ext", gate)


if __name__ == "__main__":
    unittest.main()
