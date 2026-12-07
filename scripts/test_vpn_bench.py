"""Tests for scripts/vpn_bench.py, the harness that compares chisel with VPNs (bead crs-10g.11).

The network namespaces and the contenders need root and their own binaries, so those run in the
Bench-VPN workflow; what is tested here is what does not: the netem arguments, the measuring
(a real peer and a real SOCKS5 server on loopback), the contenders' command lines and the
report.
"""

import socket
import tempfile
import threading
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

import vpn_bench as vb
from workflow_jobs import job

ROOT = Path(__file__).resolve().parent.parent


class Netem(unittest.TestCase):
    def test_no_impairment_is_no_arguments(self):
        self.assertEqual(vb.Netem().args(), [])

    def test_delay_loss_and_rate_become_tc_arguments(self):
        n = vb.Netem(delay_ms=20, loss_pct=1.5, rate_mbit=100)
        self.assertEqual(n.args(), ["delay", "20ms", "loss", "1.5%", "rate", "100mbit"])

    def test_the_profiles_cover_a_clean_a_slow_and_a_lossy_link(self):
        self.assertEqual(sorted(vb.PROFILES), ["lan", "lossy", "wan"])
        self.assertEqual(vb.PROFILES["lan"].args(), [])
        self.assertGreater(vb.PROFILES["lossy"].loss_pct, 0)
        self.assertGreater(vb.PROFILES["wan"].delay_ms, 0)


class Latency(unittest.TestCase):
    def test_median_p95_and_jitter(self):
        got = vb.summarize_latency([1.0, 2.0, 3.0, 4.0, 5.0])
        self.assertEqual(got["median"], 3.0)
        self.assertEqual(got["p95"], 5.0)
        self.assertAlmostEqual(got["jitter"], 1.0)

    def test_an_empty_run_has_no_numbers(self):
        self.assertEqual(vb.summarize_latency([]), {"median": None, "p95": None, "jitter": None})


def start_peer():
    """A peer on a free loopback port; (port, stop)."""
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    stop = threading.Event()
    threading.Thread(target=vb.serve_peer, args=(port, stop, "127.0.0.1"), daemon=True).start()
    vb.wait_port("127.0.0.1", port, 5)
    return port, stop


def start_socks(upstream_ok=True):
    """A minimal SOCKS5 server (CONNECT, IPv4 address or name) relaying to its target."""
    listener = socket.socket()
    listener.bind(("127.0.0.1", 0))
    listener.listen(4)

    def pump(a, b):
        try:
            while data := a.recv(65536):
                b.sendall(data)
        except OSError:
            pass
        finally:
            for x in (a, b):
                try:
                    x.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass

    def serve(c):
        c.recv(3)
        c.sendall(b"\x05\x00")
        head = c.recv(4)
        if head[3] == 1:
            host = socket.inet_ntoa(c.recv(4))
        else:
            host = c.recv(c.recv(1)[0]).decode()
        port = int.from_bytes(c.recv(2), "big")
        up = socket.create_connection((host, port))
        c.sendall(b"\x05\x00\x00\x01\x00\x00\x00\x00\x00\x00")
        threading.Thread(target=pump, args=(c, up), daemon=True).start()
        pump(up, c)

    def accept():
        while True:
            try:
                c, _ = listener.accept()
            except OSError:
                return
            threading.Thread(target=serve, args=(c,), daemon=True).start()

    threading.Thread(target=accept, daemon=True).start()
    return listener


class Measuring(unittest.TestCase):
    def test_a_direct_measurement_reports_every_metric(self):
        port, stop = start_peer()
        self.addCleanup(stop.set)
        got = vb.measure(("direct", None), ("127.0.0.1", port), duration=0.4, pings=20, wait=5)
        self.assertGreater(got["ready_ts"], 0)
        self.assertGreater(got["down_mbit"], 0)
        self.assertGreater(got["up_mbit"], 0)
        self.assertEqual(len(got["latency_ms"]), 20)

    def test_a_measurement_through_socks5_reaches_the_same_peer(self):
        port, stop = start_peer()
        self.addCleanup(stop.set)
        proxy = start_socks()
        self.addCleanup(proxy.close)
        via = ("socks", ("127.0.0.1", proxy.getsockname()[1]))
        got = vb.measure(via, ("127.0.0.1", port), duration=0.4, pings=10, wait=5)
        self.assertGreater(got["down_mbit"], 0)
        self.assertEqual(len(got["latency_ms"]), 10)

    def test_a_tunnel_that_never_comes_up_is_an_error_after_the_wait(self):
        s = socket.socket()
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
        s.close()
        with self.assertRaises(vb.NoTunnel):
            vb.measure(("direct", None), ("127.0.0.1", port), duration=0.1, pings=1, wait=0.5)


class Contenders(unittest.TestCase):
    def test_there_is_one_per_mode_the_issue_names(self):
        names = [c.name for c in vb.contenders()]
        for want in (
            "chisel-rs ws", "chisel-rs socks", "chisel-rs vpn-socks", "go chisel ws",
            "go chisel socks", "wireguard (kernel)", "openvpn udp", "openvpn tcp", "ssh socks",
        ):
            self.assertIn(want, names)
        self.assertEqual(len(names), len(set(names)))

    def test_chisel_commands_follow_the_cli(self):
        server, client = vb.chisel_commands("chisel", "ws", "10.99.0.1", "bench.example.org")
        self.assertEqual(server, ["chisel", "server", "--port", "8080"])
        self.assertEqual(
            client, ["chisel", "client", "http://10.99.0.1:8080", "127.0.0.1:7001:10.99.0.1:7000"]
        )
        server, client = vb.chisel_commands("chisel", "socks", "10.99.0.1", "bench.example.org")
        self.assertIn("--socks5", server)
        self.assertEqual(client[-1], "127.0.0.1:1080:socks")

    def test_the_vpn_commands_take_the_extension_domain_and_key_at_run_time(self):
        server, client = vb.chisel_commands(
            "chisel", "vpn-socks", "10.99.0.1", "bench.example.org",
            identities="/x/ids.json", identity="/x/key",
        )
        for flag in ("--extended", "--vpn"):
            self.assertIn(flag, server)
        self.assertEqual(server[server.index("--identities") + 1], "/x/ids.json")
        self.assertEqual(server[server.index("--extension-domain") + 1], "bench.example.org")
        self.assertEqual(client[client.index("--identity") + 1], "/x/key")
        self.assertIn("--vpn-socks", client)

    def test_the_identities_file_lets_the_client_reach_only_the_peer(self):
        ids = vb.identities_json("ssh-ed25519 AAAA key", "10.99.0.1")
        self.assertEqual(ids["bench"]["keys"], ["ssh-ed25519 AAAA key"])
        self.assertEqual(ids["bench"]["vpn"]["allow"], ["10.99.0.1/32"])


class WireGuard(unittest.TestCase):
    def wg_set_calls(self):
        """The `wg set` argument lists start_wireguard runs, with `run` recorded, not executed."""
        calls = []
        self.inputs = {}

        def fake_run(*argv, **kw):
            calls.append(list(argv))
            self.inputs[tuple(argv)] = kw.get("input")
            return SimpleNamespace(stdout="key\n", stderr="", returncode=0)

        with tempfile.TemporaryDirectory() as work, mock.patch.object(vb, "run", fake_run):
            vb.start_wireguard(SimpleNamespace(work=Path(work)))
        return [c for c in calls if c[:3] == ["ip", "netns", "exec"] and c[4:6] == ["wg", "set"]]

    def test_the_interface_options_come_before_the_peer(self):
        # `wg set` takes the interface's own options (listen-port, private-key) first; after
        # `peer KEY` every word is a peer option, and listen-port there is an error (crs-ysxe:
        # the first Bench-VPN run failed every wireguard row on it).
        calls = self.wg_set_calls()
        self.assertEqual(len(calls), 2)
        for argv in calls:
            peer = argv.index("peer")
            for option in ("private-key", "listen-port"):
                if option in argv:
                    self.assertLess(argv.index(option), peer, argv)

    def test_the_private_key_goes_in_on_stdin_not_by_path(self):
        # The second Bench-VPN run got `fopen: Permission denied` from wg on the key file in
        # the work directory (crs-ysxe); standard input has no path to be refused.
        for argv in self.wg_set_calls():
            self.assertEqual(argv[argv.index("private-key") + 1], "/dev/stdin", argv)
            self.assertEqual(self.inputs[tuple(argv)], "key\n")


class Commands(unittest.TestCase):
    def test_a_failed_command_says_why_in_the_error_that_reaches_the_report(self):
        # The wireguard rows said "returned non-zero exit status 1" and nothing else.
        with self.assertRaises(Exception) as caught:
            vb.run("sh", "-c", "echo bad-$((6 * 7)) >&2; exit 3")  # the argv never spells it
        self.assertIn("bad-42", str(caught.exception))


class Report(unittest.TestCase):
    RESULTS = {
        "lan": {
            "chisel-rs ws": {
                "connect_ms": 12.5, "latency": {"median": 0.4, "p95": 0.6, "jitter": 0.1},
                "down_mbit": 900.0, "up_mbit": 850.0, "cpu_s": 2.0, "rss_mb": 18.0,
            },
            "openvpn tcp": {"error": "tunnel did not come up"},
        },
    }

    def test_a_table_per_profile_with_the_better_direction(self):
        md = vb.render_markdown(self.RESULTS)
        self.assertIn("### lan", md)
        self.assertIn("↑ higher", md)
        self.assertIn("↓ lower", md)
        self.assertIn("| chisel-rs ws | 12.5 |", md)
        self.assertIn("900", md)

    def test_a_contender_that_failed_says_why_instead_of_a_row_of_numbers(self):
        md = vb.render_markdown(self.RESULTS)
        self.assertIn("| openvpn tcp | failed: tunnel did not come up |", md)

    def test_the_block_is_spliced_between_the_markers_of_the_doc(self):
        doc = (ROOT / "docs" / "bench" / "vpn-compare.md").read_text()
        self.assertIn(vb.START, doc)
        self.assertIn(vb.END, doc)
        out = vb.splice_doc(doc, "BLOCK")
        self.assertIn(vb.START + "\nBLOCK\n" + vb.END, out)


class Workflow(unittest.TestCase):
    ALL = (ROOT / ".github" / "workflows" / "nightly.yml").read_text()
    TEXT = job(ALL, "vpn-bench")

    def test_it_runs_by_hand_and_weekly_and_never_on_pull_requests(self):
        head = self.ALL.split("jobs:")[0]
        self.assertIn("workflow_dispatch:", head)
        self.assertIn("schedule:", head)
        self.assertNotIn("pull_request", head)
        # The v* tag trigger is the benchmark's (crs-n0pf); this job has no push event of its own.
        self.assertNotIn("push", self.TEXT.split("steps:")[0])

    def test_it_runs_as_root_on_a_hosted_runner_and_keeps_the_results(self):
        self.assertIn("runs-on: ubuntu-latest", self.TEXT)
        self.assertIn("sudo", self.TEXT)
        self.assertIn("scripts/vpn_bench.py", self.TEXT)
        self.assertIn("upload-artifact", self.TEXT)
        self.assertIn("GITHUB_STEP_SUMMARY", self.TEXT)


if __name__ == "__main__":
    unittest.main()
