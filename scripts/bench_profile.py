#!/usr/bin/env python3
"""Opt-in profile of one chisel client/server pair, for the Bench workflow (hosted runners only).

For one transfer through a tunnel it captures:
  * a `perf` CPU profile of the client process;
  * the sizes of the socket reads/writes the client and the server make (`strace`), which show
    what a server sends: the websocket/SSH packet sizes as they reach TCP.
The strace pass and the perf pass are separate, because strace slows the process down.

    bench_profile.py --server BIN --client BIN --out DIR [--mb 100] [--rounds 3]
"""
import argparse
import collections
import json
import os
import re
import signal
import socket
import subprocess
import sys
import threading
import time

_CALL = re.compile(r"(?:^|\s)(?:<\.\.\. )?(\w+)(?:\(.*\)| resumed>.*\))\s+=\s+(\d+)\s*$")


def summarize_strace(lines):
    """Per syscall: count, total bytes and a size -> count table, for calls that moved bytes."""
    out = {}
    for line in lines:
        m = _CALL.search(line)
        if not m or int(m.group(2)) == 0:
            continue
        name, n = m.group(1), int(m.group(2))
        s = out.setdefault(name, {"count": 0, "bytes": 0, "sizes": collections.Counter()})
        s["count"] += 1
        s["bytes"] += n
        s["sizes"][n] += 1
    return out


def render(summary, top=8):
    rows = []
    for name, s in sorted(summary.items(), key=lambda kv: -kv[1]["bytes"]):
        common = ", ".join(f"{sz}x{c}" for sz, c in s["sizes"].most_common(top))
        rows.append(f"{name}: {s['count']} calls, {s['bytes']} bytes; most common sizes: {common}")
    return "\n".join(rows)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def backend(port):
    """Sends N zero bytes to every connection that sends the line "N"."""
    srv = socket.socket()
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("127.0.0.1", port))
    srv.listen()
    chunk = bytes(1 << 20)

    def serve(conn):
        with conn:
            left = int(conn.makefile("rb").readline() or 0)
            while left:
                k = min(left, len(chunk))
                conn.sendall(chunk[:k])
                left -= k

    def loop():
        while True:
            c, _ = srv.accept()
            threading.Thread(target=serve, args=(c,), daemon=True).start()

    threading.Thread(target=loop, daemon=True).start()


def wait_port(port, within=10):
    end = time.time() + within
    while time.time() < end:
        try:
            socket.create_connection(("127.0.0.1", port), 0.2).close()
            return
        except OSError:
            time.sleep(0.01)
    raise RuntimeError(f"port {port} not ready")


def transfer(port, nbytes):
    t = time.time()
    with socket.create_connection(("127.0.0.1", port), 30) as c:
        c.settimeout(60)
        c.sendall(f"{nbytes}\n".encode())
        left = nbytes
        while left:
            data = c.recv(1 << 20)
            if not data:
                raise RuntimeError("short transfer")
            left -= len(data)
    return nbytes / (1 << 20) / (time.time() - t)


def run_pass(args, label, wrap_server=(), wrap_client=None, prefix_client=()):
    """One server+client pair; returns (client proc after exit, MB/s list)."""
    bport, sport, lport = free_port(), free_port(), free_port()
    nbytes = args.mb << 20
    backend(bport)
    devnull = subprocess.DEVNULL
    server = subprocess.Popen(
        [*wrap_server, args.server, "server", "--host", "127.0.0.1", "--port", str(sport)],
        stdout=devnull, stderr=devnull)
    wait_port(sport)
    client = subprocess.Popen(
        [*prefix_client, args.client, "client", f"http://127.0.0.1:{sport}", f"127.0.0.1:{lport}:127.0.0.1:{bport}"],
        stdout=devnull, stderr=devnull)
    wait_port(lport)
    side = wrap_client(client) if wrap_client else None
    if side:
        time.sleep(2)  # let perf attach before the transfer starts
    for attempt in range(20):  # warm up; the tunnel may need a moment after the port opens
        try:
            transfer(lport, 1 << 20)
            break
        except (RuntimeError, OSError):
            if attempt == 19:
                raise
            time.sleep(0.2)
    rates = [transfer(lport, nbytes) for _ in range(args.rounds)]
    print(f"{label}: {[round(r) for r in rates]} MB/s", flush=True)
    if side:  # perf writes its data file on SIGINT
        side.send_signal(signal.SIGINT)
        side.wait()
    for p in (client, server):
        if p:
            p.terminate()
            try:
                p.wait(10)
            except subprocess.TimeoutExpired:
                p.kill()
                p.wait()
    return rates


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--server", required=True)
    ap.add_argument("--client", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--mb", type=int, default=100)
    ap.add_argument("--rounds", type=int, default=3)
    ap.add_argument("--name", default="run")
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    path = lambda s: os.path.join(args.out, f"{args.name}.{s}")

    # Pass 1: perf on the client.
    def perf(client):
        return subprocess.Popen(
            ["perf", "record", "-F", "999", "-g", "-p", str(client.pid), "-o", path("perf.data")],
            stdout=open(path("perf.log"), "w"), stderr=subprocess.STDOUT)

    run_pass(args, args.name + " perf", wrap_client=perf)
    with open(path("perf.txt"), "w") as f:
        subprocess.run(["perf", "report", "-i", path("perf.data"), "--no-children", "--stdio",
                        "--percent-limit", "0.5"], stdout=f)

    # Pass 2: strace the server's writes.
    strace = ["strace", "-f", "-qq", "-e", "trace=write,sendto,sendmsg,writev",
              "-o", path("server.strace")]
    run_pass(args, args.name + " strace(server)", wrap_server=strace)
    # Pass 3: strace the client's reads.
    strace_client = ["strace", "-f", "-qq", "-e", "trace=read,recvfrom", "-o", path("client.strace")]
    run_pass(args, args.name + " strace(client)", prefix_client=strace_client)

    report = {}
    for side in ("server", "client"):
        with open(path(side + ".strace")) as f:
            summary = summarize_strace(f)
        text = render(summary)
        report[side] = text
        with open(path(side + ".sizes.txt"), "w") as f:
            f.write(text + "\n")
    print(json.dumps(report, indent=1))


if __name__ == "__main__":
    sys.exit(main())
