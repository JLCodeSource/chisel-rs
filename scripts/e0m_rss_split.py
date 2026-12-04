"""crs-e0m experiment only: split a chisel client's peak RSS into anonymous and file-backed pages.

Usage: e0m_rss_split.py BIN [BIN...]. For each binary, start it as server and client in front of
a local HTTP backend, pull 100 MB through the tunnel three times, and sample the client's
/proc/<pid>/status every 5 ms. Prints the peak of each field, in MB.
"""
import http.server, os, socket, subprocess, sys, threading, time, urllib.request

FIELDS = ("VmHWM", "VmRSS", "RssAnon", "RssFile", "RssShmem")
SIZE = 100 * 1024 * 1024


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


class Zeros(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200); self.send_header("Content-Length", str(SIZE)); self.end_headers()
        chunk = bytes(1 << 20)
        for _ in range(SIZE >> 20):
            self.wfile.write(chunk)

    def log_message(self, *a):
        pass


def status(pid):
    out = {}
    with open(f"/proc/{pid}/status") as f:
        for line in f:
            k, _, v = line.partition(":")
            if k in FIELDS:
                out[k] = int(v.split()[0]) / 1024
    return out


def wait_port(port):
    for _ in range(1000):
        try:
            socket.create_connection(("127.0.0.1", port), 0.1).close(); return
        except OSError:
            time.sleep(0.01)
    raise SystemExit(f"port {port} never opened")


def measure(binary):
    bport, sport, lport = free_port(), free_port(), free_port()
    backend = http.server.ThreadingHTTPServer(("127.0.0.1", bport), Zeros)
    threading.Thread(target=backend.serve_forever, daemon=True).start()
    srv = subprocess.Popen([binary, "server", "--host", "127.0.0.1", "--port", str(sport)],
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    wait_port(sport)
    cli = subprocess.Popen([binary, "client", f"http://127.0.0.1:{sport}",
                            f"127.0.0.1:{lport}:127.0.0.1:{bport}"],
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    wait_port(lport)
    peak = {k: 0.0 for k in FIELDS}
    done = threading.Event()

    def sample():
        while not done.is_set():
            for k, v in status(cli.pid).items():
                peak[k] = max(peak[k], v)
            time.sleep(0.005)

    t = threading.Thread(target=sample); t.start()
    for _ in range(3):
        with urllib.request.urlopen(f"http://127.0.0.1:{lport}/", timeout=120) as r:
            while r.read(1 << 20):
                pass
    done.set(); t.join()
    peak.update({k: v for k, v in status(cli.pid).items() if k == "VmHWM"})
    for p in (cli, srv):
        p.terminate(); p.wait()
    backend.shutdown()
    return peak


if __name__ == "__main__":
    print("| binary | round | " + " | ".join(FIELDS) + " |")
    print("|---|---|" + "---:|" * len(FIELDS))
    for rnd in (1, 2, 3):
        for b in sys.argv[1:]:
            p = measure(b)
            print(f"| {os.path.basename(b)} | {rnd} | " + " | ".join(f"{p[k]:.2f}" for k in FIELDS) + " |")
