"""Tests for scripts/vpn_flame.py (crs-2yzn): perf flamegraphs of the chisel client and server
in a Bench-VPN run, and saying why when there can be none. perf and inferno are stand-ins."""

import os
import stat
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import vpn_flame as flame

# `perf record ... -o F` writes F and, when it has a -p, waits to be interrupted;
# `perf script -i F` prints F.
PERF = """#!/bin/sh
cmd=$1; shift
while [ $# -gt 0 ]; do
  case $1 in -o) out=$2; shift;; -i) in=$2; shift;; -p) pid=$2; shift;; esac
  shift
done
if [ "$cmd" = script ]; then cat "$in"; exit; fi
echo "samples of ${pid:-probe}" > "$out"
[ -n "$pid" ] || exit 0
trap 'exit 0' INT
while :; do sleep 0.05; done
"""


class Flame(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        self.bin = self.dir / "bin"
        self.bin.mkdir()
        self.out = self.dir / "flame"
        patch = mock.patch.dict(os.environ, {"PATH": f"{self.bin}:/usr/bin:/bin"})
        patch.start()
        self.addCleanup(patch.stop)

    def tool(self, name, script):
        path = self.bin / name
        path.write_text(script)
        path.chmod(path.stat().st_mode | stat.S_IEXEC)

    def tools(self):
        self.tool("perf", PERF)
        self.tool("inferno-collapse-perf", "#!/bin/sh\ncat\n")
        self.tool("inferno-flamegraph", "#!/bin/sh\necho '<svg>'; cat; echo '</svg>'\n")

    def test_a_missing_perf_or_inferno_is_the_reason(self):
        with mock.patch.dict(os.environ, {"PATH": str(self.bin)}):
            self.assertIn("perf", flame.unavailable())
            self.tool("perf", "#!/bin/sh\n")
            self.assertIn("inferno", flame.unavailable())

    def test_a_perf_that_cannot_record_is_the_reason_in_its_own_words(self):
        self.tools()
        self.tool("perf", "#!/bin/sh\necho 'WARNING: perf not found for kernel 9' >&2; exit 2\n")
        self.assertIn("perf not found for kernel 9", flame.unavailable())

    def test_with_the_tools_it_is_available(self):
        self.tools()
        self.assertIsNone(flame.unavailable())

    def test_each_process_gets_a_flamegraph_and_the_raw_samples_are_dropped(self):
        self.tools()
        rec = flame.Recorder(self.out)
        rec.start("lan chisel-rs vpn-tun +jumbo server", 111)
        rec.start("lan chisel-rs vpn-tun +jumbo client", 222)
        rec.stop()
        server = self.out / "lan-chisel-rs-vpn-tun-jumbo-server.svg"
        self.assertIn("samples of 111", server.read_text())
        self.assertIn("samples of 222", (self.out / "lan-chisel-rs-vpn-tun-jumbo-client.svg").read_text())
        self.assertEqual(list(self.out.glob("*.data")), [])

    def test_the_notes_list_the_graphs_or_say_why_there_are_none(self):
        flame.note(self.out, "perf is not installed")
        self.assertIn("No flamegraphs: perf is not installed", (self.out / "README.md").read_text())
        (self.out / "a-server.svg").write_text("<svg/>")
        flame.note(self.out)
        self.assertIn("a-server.svg", (self.out / "README.md").read_text())

    def test_a_run_that_made_none_says_so(self):
        flame.note(self.out)
        self.assertIn("No flamegraphs", (self.out / "README.md").read_text())


if __name__ == "__main__":
    unittest.main()
