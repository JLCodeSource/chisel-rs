#!/usr/bin/env python3
"""Experiment for crs-byw4 (never to merge): time each step of a Go client's connect against a
server from a loopback packet capture. Usage: byw4_connect_trace.py GO_BIN RUST_BIN N"""
import os, socket, statistics, subprocess, sys, tempfile, threading, time, http.server, re

GO, RUST, N = sys.argv[1], sys.argv[2], int(sys.argv[3])

class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def do_GET(self):
        self.send_response(200); self.send_header("Content-Length", "1"); self.end_headers(); self.wfile.write(b"x")
    def log_message(self, *a): pass

backend = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
threading.Thread(target=backend.serve_forever, daemon=True).start()
BP = backend.server_address[1]

def free():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p

def wait_port(p, t=10):
    end = time.time() + t
    while time.time() < end:
        try: socket.create_connection(("127.0.0.1", p), 0.2).close(); return
        except OSError: time.sleep(0.002)
    raise RuntimeError(f"port {p}")

def probe(lp):
    try:
        c = socket.create_connection(("127.0.0.1", lp), 2)
        c.sendall(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n"); c.settimeout(2)
        d = c.recv(4096); c.close(); return d.startswith(b"HTTP/1.1 200")
    except OSError: return False

def one(server, d, i):
    sp, lp = free(), free()
    srv = subprocess.Popen([server, "server", "--host", "127.0.0.1", "--port", str(sp)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    wait_port(sp)
    pcap = os.path.join(d, f"{i}.pcap")
    td = subprocess.Popen(["tcpdump", "-i", "lo", "-n", "-U", "--immediate-mode", "-s", "200", "-Z", "root", "-w", pcap, f"tcp port {sp}"], stdout=subprocess.DEVNULL, stderr=open(pcap + ".err", "w"))
    time.sleep(0.5)
    t0 = time.monotonic()
    cli = subprocess.Popen([GO, "client", f"http://127.0.0.1:{sp}", f"127.0.0.1:{lp}:127.0.0.1:{BP}"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    wait_port(lp)
    while not probe(lp): time.sleep(0.002)
    ready = (time.monotonic() - t0) * 1000
    time.sleep(0.2)
    cli.terminate(); cli.wait(); time.sleep(0.2); time.sleep(0.3); td.send_signal(2); td.wait(); srv.terminate(); srv.wait()
    r = subprocess.run(["tcpdump", "-r", pcap, "-n", "-tt"], capture_output=True, text=True)
    out = r.stdout
    if False:
        print("DEBUG", i, open(pcap + ".err").read()[:300], os.path.getsize(pcap), r.stderr[:300], out[:600], sep="\n", flush=True)
    bursts = []  # [dir, start, end, bytes]
    for line in out.splitlines():
        m = re.match(r"(\d+\.\d+) IP 127\.0\.0\.1\.(\d+) > 127\.0\.0\.1\.(\d+):.*length (\d+)", line)
        if not m or int(m.group(4)) == 0: continue
        t, dst, n = float(m.group(1)), int(m.group(3)), int(m.group(4))
        dr = ">" if dst == sp else "<"
        if bursts and bursts[-1][0] == dr: bursts[-1][2] = t; bursts[-1][3] += n
        else: bursts.append([dr, t, t, n])
    return ready, bursts

res = {"go-go": [], "go-rust": []}
with tempfile.TemporaryDirectory() as d:
    for i in range(N):
        for name, s in (("go-go", GO), ("go-rust", RUST)):
            res[name].append(one(s, d, f"{name}-{i}"))
for name, runs in res.items():
    print(f"### {name}: tunnel_ready median {statistics.median(r for r, _ in runs):.2f} ms over {len(runs)}")
    shapes = {}
    for _, b in runs: shapes.setdefault(tuple((x[0], x[3]) for x in b[:16]), []).append(b)
    shape, group = max(shapes.items(), key=lambda kv: len(kv[1]))
    print(f"most common shape: {len(group)}/{len(runs)} runs; {len(shapes)} shapes")
    print("step dir bytes  gap_from_prev_ms(median)  t_from_first_ms(median)")
    for k in range(min(16, len(shape))):
        gaps = [(b[k][1] - b[k-1][2]) * 1000 if k else 0 for b in group]
        ts = [(b[k][1] - b[0][1]) * 1000 for b in group]
        print(f"{k:3} {shape[k][0]} {shape[k][1]:6} {statistics.median(gaps):8.3f} {statistics.median(ts):8.3f}")
    print()
