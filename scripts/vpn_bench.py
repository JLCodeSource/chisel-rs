#!/usr/bin/env python3
"""Compare chisel with popular VPNs on one emulated link (bead crs-10g.11).

A client and a server network namespace are joined by a veth pair with tc netem on both ends
(latency, loss, a rate), and each contender, a tunnel from the client to a peer behind the
server, is started, measured and stopped on it. Every contender is measured by the same code:

- connect time: from starting the tunnel's client side to the first answer through it;
- latency: a 1-byte ping-pong over one connection (median, p95, jitter);
- throughput, both ways: a fixed time of bulk data over one connection, in Mbit/s;
- CPU: the whole host's busy time while the throughput ran (kernel WireGuard has no process to
  ask), and the resident memory of the tunnel's processes (none for a kernel tunnel).

A contender reaches the peer in one of two ways, `direct` (a local forwarded port, or a routed
tunnel address) or through a SOCKS5 proxy. It needs root: the Bench-VPN workflow uses sudo, and
without root the script re-runs itself in a user and network namespace of its own, where the
chisel contenders work and the kernel ones (WireGuard, OpenVPN, sshd) may not.

    scripts/vpn_bench.py run --chisel-rs <target dir>/release/chisel --chisel-go /path/chisel-go \
        --json vpn.json --md vpn.md
    scripts/vpn_bench.py doc --json vpn.json --doc docs/bench/vpn-compare.md
"""

import argparse
import json
import os
import select
import shutil
import signal
import socket
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable

START = "<!-- VPNBENCH:START -->"
END = "<!-- VPNBENCH:END -->"

NS_CLIENT, NS_SERVER = "vb-client", "vb-server"
SERVER_IP, CLIENT_IP = "10.99.0.1", "10.99.0.2"
PEER_PORT = 7000
CHUNK = b"x" * 65536


# ---- the emulated link -------------------------------------------------------------------


@dataclass(frozen=True)
class Netem:
    """What tc netem does to each direction of the link."""

    delay_ms: float = 0
    loss_pct: float = 0
    rate_mbit: float = 0

    def args(self):
        out = []
        if self.delay_ms:
            out += ["delay", f"{self.delay_ms:g}ms"]
        if self.loss_pct:
            out += ["loss", f"{self.loss_pct:g}%"]
        if self.rate_mbit:
            out += ["rate", f"{self.rate_mbit:g}mbit"]
        return out


# Delays are per direction, so the round trip is twice the delay.
PROFILES = {
    "lan": Netem(),
    "wan": Netem(delay_ms=20, rate_mbit=100),
    "lossy": Netem(delay_ms=20, loss_pct=1, rate_mbit=100),
}


# ---- measuring ---------------------------------------------------------------------------


class NoTunnel(Exception):
    """Nothing answered through the tunnel within the wait."""


def percentile(sorted_values, p):
    """The nearest-rank p-th percentile of an ascending list."""
    rank = max(1, -(-len(sorted_values) * p // 100))
    return sorted_values[int(rank) - 1]


def summarize_latency(samples):
    if not samples:
        return {"median": None, "p95": None, "jitter": None}
    ordered = sorted(samples)
    # Jitter as RFC 3550 means it: the mean change from one sample to the next, in arrival order.
    steps = [abs(b - a) for a, b in zip(samples, samples[1:])]
    return {
        "median": statistics.median(ordered),
        "p95": percentile(ordered, 95),
        "jitter": statistics.mean(steps) if steps else 0.0,
    }


def wait_port(host, port, timeout):
    deadline = time.time() + timeout
    while True:
        try:
            socket.create_connection((host, port), timeout=1).close()
            return True
        except OSError:
            if time.time() > deadline:
                return False
            time.sleep(0.1)


def read_line(conn):
    line = b""
    while not line.endswith(b"\n"):
        byte = conn.recv(1)
        if not byte:
            break
        line += byte
    return line.decode().strip()


def serve_peer(port, stop, host="0.0.0.0"):
    """The peer behind the tunnel: PING echoes each byte, UP counts what it is sent and says how
    much and how long, DOWN <seconds> sends bulk data for that long."""
    listener = socket.socket()
    listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    listener.bind((host, port))
    listener.listen(16)

    def handle(conn):
        with conn:
            conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            mode = read_line(conn).split()
            if not mode:
                return
            try:
                if mode[0] == "PING":
                    while data := conn.recv(1):
                        conn.sendall(data)
                elif mode[0] == "UP":
                    total, first = 0, None
                    while data := conn.recv(262144):
                        first = first or time.time()
                        total += len(data)
                    elapsed = time.time() - first if first else 0
                    conn.sendall(f"{total} {elapsed}\n".encode())
                elif mode[0] == "DOWN":
                    end = time.time() + float(mode[1])
                    while time.time() < end:
                        conn.sendall(CHUNK)
            except OSError:
                pass

    listener.settimeout(0.2)
    while not stop.is_set():
        try:
            conn, _ = listener.accept()
        except socket.timeout:
            continue
        except OSError:
            break
        threading.Thread(target=handle, args=(conn,), daemon=True).start()
    listener.close()


def socks5_connect(proxy, host, port, timeout=10):
    """A connection to host:port through the SOCKS5 proxy at proxy (host, port); an IPv4 literal
    goes as an address, anything else as a name for the proxy to resolve."""
    conn = socket.create_connection(proxy, timeout=timeout)
    try:
        conn.sendall(b"\x05\x01\x00")
        if conn.recv(2) != b"\x05\x00":
            raise OSError("socks5: no acceptable method")
        try:
            addr = b"\x01" + socket.inet_aton(host)
        except OSError:
            addr = b"\x03" + bytes([len(host)]) + host.encode()
        conn.sendall(b"\x05\x01\x00" + addr + port.to_bytes(2, "big"))
        head = conn.recv(4)
        if len(head) < 4 or head[1] != 0:
            raise OSError(f"socks5: connect refused ({head!r})")
        rest = {1: 4, 4: 16}.get(head[3])
        if rest is None:
            rest = conn.recv(1)[0]
        got = 0
        while got < rest + 2:
            chunk = conn.recv(rest + 2 - got)
            if not chunk:
                raise OSError("socks5: short reply")
            got += len(chunk)
        return conn
    except BaseException:
        conn.close()
        raise


def measure(via, target, duration, pings, wait):
    """Measure the tunnel `via` ("direct", None) or ("socks", (host, port)) to the peer at
    target (host, port): when it first answers, ping-pong latency, and bulk throughput."""
    kind, proxy = via
    host, port = target

    def open_conn():
        conn = (
            socks5_connect(proxy, host, port)
            if kind == "socks"
            else socket.create_connection((host, port), timeout=5)
        )
        conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        conn.settimeout(duration + 20)
        return conn

    def ping_conn(conn):
        conn.sendall(b"PING\n")

    deadline = time.time() + wait
    while True:
        try:
            conn = open_conn()
            ping_conn(conn)
            conn.sendall(b"x")
            if conn.recv(1) == b"x":
                ready_ts = time.time()
                break
            conn.close()
        except OSError:
            pass
        if time.time() > deadline:
            raise NoTunnel(f"no answer through the tunnel within {wait:g}s")
        time.sleep(0.2)
    latencies = []
    for _ in range(pings):
        start = time.perf_counter()
        conn.sendall(b"x")
        conn.recv(1)
        latencies.append((time.perf_counter() - start) * 1000)
    conn.close()

    down = open_conn()
    down.sendall(f"DOWN {duration}\n".encode())
    total, first, last = 0, None, None
    try:
        while data := down.recv(262144):
            first = first or time.time()
            last = time.time()
            total += len(data)
    except OSError:
        pass
    down.close()
    down_mbit = total * 8 / (last - first) / 1e6 if first and last and last > first else 0.0

    up = open_conn()
    up.sendall(b"UP\n")
    end = time.time() + duration
    try:
        while time.time() < end:
            up.sendall(CHUNK)
        up.shutdown(socket.SHUT_WR)
        sent, elapsed = read_line(up).split()
        up_mbit = int(sent) * 8 / float(elapsed) / 1e6 if float(elapsed) > 0 else 0.0
    except (OSError, ValueError):
        up_mbit = 0.0
    up.close()
    return {
        "ready_ts": ready_ts,
        "latency_ms": latencies,
        "down_mbit": down_mbit,
        "up_mbit": up_mbit,
    }


# ---- the contenders' command lines -------------------------------------------------------


def chisel_commands(binary, kind, server_ip, domain, identities=None, identity=None):
    """(server argv, client argv) of a chisel contender: "ws" (a forwarded port), "socks" (a
    SOCKS remote) or "vpn-socks" (VPN userspace mode, needing extended chisel-rs)."""
    url = f"http://{server_ip}:8080"
    server = [binary, "server", "--port", "8080"]
    if kind == "ws":
        return server, [binary, "client", url, f"127.0.0.1:7001:{server_ip}:{PEER_PORT}"]
    if kind == "socks":
        return server + ["--socks5"], [binary, "client", url, "127.0.0.1:1080:socks"]
    if kind == "vpn-socks":
        server += ["--extended", "--extension-domain", domain, "--vpn", "--identities", identities]
        client = [
            binary, "client", "--extended", "--extension-domain", domain,
            "--identity", identity, "--vpn-socks", "127.0.0.1:1081", url,
        ]
        return server, client
    raise ValueError(kind)


def identities_json(public_key, peer_ip):
    """An identities file whose one client key may use the VPN to reach only the peer."""
    return {
        "bench": {
            "keys": [public_key],
            "remotes": ["*"],
            "vpn": {"allow": [f"{peer_ip}/32"]},
        }
    }


# ---- namespaces and processes ------------------------------------------------------------


def ssh_key(path):
    """An unencrypted ed25519 key at path (made once); the path."""
    if not Path(path).exists():
        run("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(path))
    return Path(path)


def run(*argv, check=True, **kw):
    try:
        return subprocess.run(list(argv), check=check, capture_output=True, text=True, **kw)
    except subprocess.CalledProcessError as e:
        # The report shows only this text, so it carries the command's own complaint.
        why = (e.stderr or "").strip()
        raise RuntimeError(f"{e}{': ' + why if why else ''}") from e


def ns_argv(ns, argv):
    return ["ip", "netns", "exec", ns] + list(argv)


def setup_topology(netem):
    teardown_topology()
    run("ip", "netns", "add", NS_CLIENT)
    run("ip", "netns", "add", NS_SERVER)
    run("ip", "link", "add", "name", "vbc0", "type", "veth", "peer", "name", "vbs0")
    run("ip", "link", "set", "vbc0", "netns", NS_CLIENT)
    run("ip", "link", "set", "vbs0", "netns", NS_SERVER)
    for ns, dev, ip in ((NS_CLIENT, "vbc0", CLIENT_IP), (NS_SERVER, "vbs0", SERVER_IP)):
        run("ip", "-n", ns, "addr", "add", f"{ip}/24", "dev", dev)
        run("ip", "-n", ns, "link", "set", dev, "up")
        run("ip", "-n", ns, "link", "set", "lo", "up")
        if netem.args():
            run("ip", "netns", "exec", ns, "tc", "qdisc", "add", "dev", dev, "root", "netem", *netem.args())


def teardown_topology():
    for ns in (NS_CLIENT, NS_SERVER):
        run("ip", "netns", "delete", ns, check=False)


@dataclass
class Procs:
    """The processes of one run, each in its own session so a stop reaches its children."""

    items: list = field(default_factory=list)
    logdir: Path = Path(".")

    def spawn(self, ns, argv, name):
        log = open(self.logdir / f"{name}.log", "ab")
        proc = subprocess.Popen(
            ns_argv(ns, argv) if ns else argv,
            stdout=log, stderr=subprocess.STDOUT, start_new_session=True,
        )
        self.items.append(proc)
        return proc

    def stop(self, procs=None):
        for proc in list(procs if procs is not None else self.items):
            try:
                os.killpg(proc.pid, signal.SIGTERM)
            except OSError:
                pass
        for proc in list(procs if procs is not None else self.items):
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except OSError:
                    pass
            if proc in self.items:
                self.items.remove(proc)


def wait_listen(ns, host, port, timeout=15):
    """Wait until host:port accepts, as seen from namespace ns."""
    here = str(Path(__file__).resolve())
    r = run(*ns_argv(ns, [sys.executable, here, "waitport", host, str(port), str(timeout)]), check=False)
    return r.returncode == 0


def busy_seconds():
    """The whole host's busy CPU time so far, in seconds."""
    fields = [int(x) for x in Path("/proc/stat").read_text().splitlines()[0].split()[1:]]
    user, nice, system, idle, iowait, irq, softirq, steal = fields[:8]
    return (user + nice + system + irq + softirq + steal) / os.sysconf("SC_CLK_TCK")


def group_rss_kb(pgids):
    """The resident memory of every process whose process group is in pgids."""
    total = 0
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            stat = (entry / "stat").read_text()
            pgrp = int(stat.rsplit(")", 1)[1].split()[2])
            if pgrp not in pgids:
                continue
            for line in (entry / "status").read_text().splitlines():
                if line.startswith("VmRSS:"):
                    total += int(line.split()[1])
        except (OSError, ValueError, IndexError):
            continue
    return total


class RssSampler(threading.Thread):
    """The peak resident memory of some process groups, sampled while a run goes on."""

    def __init__(self, pgids):
        super().__init__(daemon=True)
        self.pgids, self.peak, self._stop_event = set(pgids), 0, threading.Event()

    def run(self):
        while not self._stop_event.is_set():
            self.peak = max(self.peak, group_rss_kb(self.pgids))
            time.sleep(0.25)

    def finish(self):
        self._stop_event.set()
        self.join()
        return self.peak


# ---- the contenders ----------------------------------------------------------------------


@dataclass
class Tunnel:
    """A tunnel that is up: how to reach the peer through it, when its client side started, and
    the processes whose memory it costs."""

    via: tuple
    target: tuple
    t0: float
    pids: list = field(default_factory=list)
    undo: Callable = lambda: None


@dataclass
class Env:
    work: Path
    procs: Procs
    chisel_rs: str
    chisel_go: str
    domain: str
    keep: list = field(default_factory=list)  # the peer, which outlives every contender


def peer_target():
    return (SERVER_IP, PEER_PORT)


def chisel_contender(binary_attr, kind):
    def start(env):
        binary = getattr(env, binary_attr)
        identities = identity = None
        if kind == "vpn-socks":
            identity = str(ssh_key(env.work / "chisel-key"))
            identities = str(env.work / "identities.json")
            public = Path(identity + ".pub").read_text().strip()
            Path(identities).write_text(json.dumps(identities_json(public, SERVER_IP)))
        server, client = chisel_commands(binary, kind, SERVER_IP, env.domain, identities, identity)
        s = env.procs.spawn(NS_SERVER, server, f"{binary_attr}-{kind}-server")
        if not wait_listen(NS_SERVER, SERVER_IP, 8080):
            raise RuntimeError("the chisel server did not listen")
        t0 = time.time()
        c = env.procs.spawn(NS_CLIENT, client, f"{binary_attr}-{kind}-client")
        if kind == "ws":
            return Tunnel(("direct", None), ("127.0.0.1", 7001), t0, [s.pid, c.pid])
        port = 1081 if kind == "vpn-socks" else 1080
        return Tunnel(("socks", ("127.0.0.1", port)), peer_target(), t0, [s.pid, c.pid])

    return start


def start_wireguard(env):
    keys = {}
    for side in ("server", "client"):
        private = run("wg", "genkey").stdout.strip()
        public = run("wg", "pubkey", input=private + "\n").stdout.strip()
        keys[side] = (private, public)
    addrs = {"server": "10.100.0.1", "client": "10.100.0.2"}
    for side, ns, other in (("server", NS_SERVER, "client"), ("client", NS_CLIENT, "server")):
        run("ip", "-n", ns, "link", "add", "wg0", "type", "wireguard")
        # The interface's options come first: after `peer KEY` every word is a peer option.
        # The private key goes in on stdin: wg got "fopen: Permission denied" on a key file.
        settings = ["wg", "set", "wg0", "private-key", "/dev/stdin"]
        if side == "server":
            settings += ["listen-port", "51820"]
        settings += ["peer", keys[other][1], "allowed-ips", f"{addrs[other]}/32"]
        if side == "client":
            settings += ["endpoint", f"{SERVER_IP}:51820"]
        run(*ns_argv(ns, settings), input=keys[side][0] + "\n")
        run("ip", "-n", ns, "addr", "add", f"{addrs[side]}/24", "dev", "wg0")
        run("ip", "-n", ns, "link", "set", "wg0", "mtu", "1420", "up")
    return Tunnel(("direct", None), ("10.100.0.1", PEER_PORT), time.time())


def openssl_cert(env, name):
    key, cert = env.work / f"{name}.key", env.work / f"{name}.crt"
    run("openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1",
        "-nodes", "-keyout", str(key), "-out", str(cert), "-subj", f"/CN={name}", "-days", "2")
    out = run("openssl", "x509", "-in", str(cert), "-noout", "-fingerprint", "-sha256").stdout
    return key, cert, out.split("=", 1)[1].strip()


def start_openvpn(proto):
    def start(env):
        skey, scert, sfp = openssl_cert(env, f"ovpn-server-{proto}")
        ckey, ccert, cfp = openssl_cert(env, f"ovpn-client-{proto}")
        common = ["--dev", "tun", "--dev-type", "tun", "--verb", "3", "--dh", "none",
                  "--data-ciphers", "AES-256-GCM", "--disable-dco"]
        server = ["openvpn", *common, "--tls-server", "--ifconfig", "10.101.0.1", "10.101.0.2",
                  "--cert", str(scert), "--key", str(skey), "--peer-fingerprint", cfp,
                  "--proto", "tcp-server" if proto == "tcp" else "udp",
                  "--local", SERVER_IP, "--port", "1194"]
        client = ["openvpn", *common, "--tls-client", "--ifconfig", "10.101.0.2", "10.101.0.1",
                  "--cert", str(ccert), "--key", str(ckey), "--peer-fingerprint", sfp,
                  "--proto", "tcp-client" if proto == "tcp" else "udp",
                  "--remote", SERVER_IP, "1194", "--nobind"]
        s = env.procs.spawn(NS_SERVER, server, f"openvpn-{proto}-server")
        time.sleep(1.5)
        t0 = time.time()
        c = env.procs.spawn(NS_CLIENT, client, f"openvpn-{proto}-client")
        return Tunnel(("direct", None), ("10.101.0.1", PEER_PORT), t0, [s.pid, c.pid])

    return start


def start_ssh_socks(env):
    key = ssh_key(env.work / "ssh-key")
    hostkey = ssh_key(env.work / "ssh-host")
    authorized = env.work / "authorized_keys"
    shutil.copy(str(key) + ".pub", authorized)
    os.chmod(authorized, 0o600)
    Path("/run/sshd").mkdir(exist_ok=True)
    user = os.environ.get("USER") or run("id", "-un").stdout.strip()
    sshd = shutil.which("sshd") or "/usr/sbin/sshd"
    server = [sshd, "-D", "-e", "-h", str(hostkey), "-p", "2222", "-o", f"ListenAddress={SERVER_IP}",
              "-o", f"AuthorizedKeysFile={authorized}", "-o", "StrictModes=no",
              "-o", "PidFile=none", "-o", "UsePAM=no", "-o", "PermitRootLogin=yes",
              "-o", "PasswordAuthentication=no"]
    s = env.procs.spawn(NS_SERVER, server, "ssh-server")
    if not wait_listen(NS_SERVER, SERVER_IP, 2222):
        raise RuntimeError("sshd did not listen")
    t0 = time.time()
    client = ["ssh", "-N", "-D", "127.0.0.1:1082", "-p", "2222", "-i", str(key),
              "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null",
              "-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes", f"{user}@{SERVER_IP}"]
    c = env.procs.spawn(NS_CLIENT, client, "ssh-client")
    return Tunnel(("socks", ("127.0.0.1", 1082)), peer_target(), t0, [s.pid, c.pid])


@dataclass
class Contender:
    name: str
    start: Callable
    needs: tuple = ()  # binaries this contender runs


def contenders():
    return [
        Contender("chisel-rs ws", chisel_contender("chisel_rs", "ws")),
        Contender("chisel-rs socks", chisel_contender("chisel_rs", "socks")),
        Contender("chisel-rs vpn-socks", chisel_contender("chisel_rs", "vpn-socks"), ("ssh-keygen",)),
        Contender("go chisel ws", chisel_contender("chisel_go", "ws")),
        Contender("go chisel socks", chisel_contender("chisel_go", "socks")),
        Contender("wireguard (kernel)", start_wireguard, ("wg",)),
        Contender("openvpn udp", start_openvpn("udp"), ("openvpn", "openssl")),
        Contender("openvpn tcp", start_openvpn("tcp"), ("openvpn", "openssl")),
        Contender("ssh socks", start_ssh_socks, ("ssh", "ssh-keygen")),
    ]


# ---- running -----------------------------------------------------------------------------


def measure_in_ns(tunnel, duration, pings, wait):
    here = str(Path(__file__).resolve())
    kind, proxy = tunnel.via
    argv = [sys.executable, here, "measure", "--target", f"{tunnel.target[0]}:{tunnel.target[1]}",
            "--duration", str(duration), "--pings", str(pings), "--wait", str(wait)]
    if kind == "socks":
        argv += ["--socks", f"{proxy[0]}:{proxy[1]}"]
    r = run(*ns_argv(NS_CLIENT, argv), check=False)
    if r.returncode != 0:
        reason = (r.stderr.strip().splitlines() or ["measurement failed"])[-1]
        raise RuntimeError(reason)
    return json.loads(r.stdout)


def run_contender(c, env, duration, pings, wait):
    tunnel = c.start(env)
    try:
        sampler = RssSampler(tunnel.pids)
        sampler.start()
        cpu0 = busy_seconds()
        got = measure_in_ns(tunnel, duration, pings, wait)
        cpu = busy_seconds() - cpu0
        rss_kb = sampler.finish()
        return {
            "connect_ms": (got["ready_ts"] - tunnel.t0) * 1000,
            "latency": summarize_latency(got["latency_ms"]),
            "down_mbit": got["down_mbit"],
            "up_mbit": got["up_mbit"],
            "cpu_s": cpu,
            "rss_mb": rss_kb / 1024 if rss_kb else None,
        }
    finally:
        env.procs.stop([p for p in env.procs.items if p not in env.keep])
        for ns in (NS_CLIENT, NS_SERVER):
            run("ip", "-n", ns, "link", "delete", "wg0", check=False)
            run("ip", "-n", ns, "link", "delete", "tun0", check=False)


def run_all(args):
    work = Path(tempfile.mkdtemp(prefix="vpn-bench-"))
    logs = Path(args.logs)
    logs.mkdir(parents=True, exist_ok=True)
    results = {}
    only = set(args.only.split(",")) if args.only else None
    for profile in args.profiles.split(","):
        netem = PROFILES[profile]
        setup_topology(netem)
        procs = Procs(logdir=logs)
        env = Env(work, procs, args.chisel_rs, args.chisel_go, f"bench-{os.getpid()}.example.org")
        here = str(Path(__file__).resolve())
        procs.spawn(NS_SERVER, [sys.executable, here, "peer", "--port", str(PEER_PORT)], "peer")
        wait_listen(NS_SERVER, SERVER_IP, PEER_PORT)
        env.keep = list(procs.items)
        results[profile] = {}
        for c in contenders():
            if only and c.name not in only:
                continue
            print(f"== {profile}: {c.name}", flush=True)
            missing = [b for b in c.needs if not shutil.which(b)]
            try:
                if missing:
                    raise RuntimeError(f"{', '.join(missing)} not installed")
                results[profile][c.name] = run_contender(c, env, args.duration, args.pings, args.wait)
            except Exception as e:  # one contender failing must not stop the rest
                results[profile][c.name] = {"error": str(e) or type(e).__name__}
                print(f"   failed: {e}", flush=True)
        procs.stop()
        teardown_topology()
    shutil.rmtree(work, ignore_errors=True)
    return results


# ---- the report --------------------------------------------------------------------------

COLUMNS = [
    ("connect ms", "↓ lower", lambda r: r["connect_ms"]),
    ("latency median ms", "↓ lower", lambda r: r["latency"]["median"]),
    ("latency p95 ms", "↓ lower", lambda r: r["latency"]["p95"]),
    ("jitter ms", "↓ lower", lambda r: r["latency"]["jitter"]),
    ("download Mbit/s", "↑ higher", lambda r: r["down_mbit"]),
    ("upload Mbit/s", "↑ higher", lambda r: r["up_mbit"]),
    ("host CPU s", "↓ lower", lambda r: r["cpu_s"]),
    ("tunnel RSS MB", "↓ lower", lambda r: r["rss_mb"]),
]


def cell(value):
    return "n/a" if value is None else f"{value:.1f}"


def render_markdown(results):
    out = []
    for profile, rows in results.items():
        netem = PROFILES.get(profile)
        detail = f" ({' '.join(netem.args())} each way)" if netem and netem.args() else ""
        out += [f"### {profile}{detail}", ""]
        out.append("| Contender | " + " | ".join(c[0] for c in COLUMNS) + " |")
        out.append("|---|" + "---:|" * len(COLUMNS))
        out.append("| **Better** | " + " | ".join(c[1] for c in COLUMNS) + " |")
        for name, row in rows.items():
            if "error" in row:
                out.append(f"| {name} | failed: {row['error']} |")
            else:
                out.append(f"| {name} | " + " | ".join(cell(c[2](row)) for c in COLUMNS) + " |")
        out.append("")
    return "\n".join(out)


def splice_doc(doc, block):
    i, j = doc.find(START), doc.find(END)
    if i < 0 or j < i:
        raise ValueError(f"the doc needs {START} and {END} markers")
    return doc[: i + len(START)] + "\n" + block + "\n" + doc[j:]


# ---- command line ------------------------------------------------------------------------


def enter_rootless():
    """Re-run this script as root in its own user and network namespace, with /run to itself so
    `ip netns` works."""
    os.execvp("unshare", ["unshare", "-Urnm", sys.executable] + sys.argv + ["--in-userns"])


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("run", help="run the contenders over each profile")
    r.add_argument("--chisel-rs", required=True)
    r.add_argument("--chisel-go", required=True)
    r.add_argument("--profiles", default=",".join(PROFILES))
    r.add_argument("--only", default="", help="comma-separated contender names")
    r.add_argument("--duration", type=float, default=5, help="seconds of bulk data each way")
    r.add_argument("--pings", type=int, default=100)
    r.add_argument("--wait", type=float, default=30, help="seconds to wait for a tunnel")
    r.add_argument("--logs", default="vpn-bench-logs")
    r.add_argument("--json", default="vpn-bench.json")
    r.add_argument("--md", default="vpn-bench.md")
    r.add_argument("--in-userns", action="store_true", help=argparse.SUPPRESS)
    pe = sub.add_parser("peer")
    pe.add_argument("--port", type=int, default=PEER_PORT)
    m = sub.add_parser("measure")
    m.add_argument("--target", required=True)
    m.add_argument("--socks", default="")
    m.add_argument("--duration", type=float, default=5)
    m.add_argument("--pings", type=int, default=100)
    m.add_argument("--wait", type=float, default=30)
    w = sub.add_parser("waitport")
    w.add_argument("host")
    w.add_argument("port", type=int)
    w.add_argument("timeout", type=float)
    d = sub.add_parser("doc", help="splice a results file into docs/bench/vpn-compare.md")
    d.add_argument("--json", required=True)
    d.add_argument("--doc", required=True)
    d.add_argument("--note", default="")
    args = p.parse_args(argv)

    if args.cmd == "peer":
        stop = threading.Event()
        signal.signal(signal.SIGTERM, lambda *_: stop.set())
        serve_peer(args.port, stop)
    elif args.cmd == "waitport":
        return 0 if wait_port(args.host, args.port, args.timeout) else 1
    elif args.cmd == "measure":
        host, port = args.target.rsplit(":", 1)
        via = ("direct", None)
        if args.socks:
            sh, sp = args.socks.rsplit(":", 1)
            via = ("socks", (sh, int(sp)))
        try:
            print(json.dumps(measure(via, (host, int(port)), args.duration, args.pings, args.wait)))
        except NoTunnel as e:
            print(e, file=sys.stderr)
            return 1
    elif args.cmd == "doc":
        results = json.loads(Path(args.json).read_text())
        block = (args.note + "\n\n" if args.note else "") + render_markdown(results)
        path = Path(args.doc)
        path.write_text(splice_doc(path.read_text(), block))
    elif args.cmd == "run":
        if os.geteuid() != 0 and not args.in_userns:
            enter_rootless()
        if args.in_userns:
            subprocess.run(["mount", "-t", "tmpfs", "tmpfs", "/run"], check=True)
            Path("/run/netns").mkdir(exist_ok=True)
        results = run_all(args)
        Path(args.json).write_text(json.dumps(results, indent=2))
        md = render_markdown(results)
        Path(args.md).write_text(md)
        print(md)
    return 0


if __name__ == "__main__":
    sys.exit(main())
