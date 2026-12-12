"""perf flamegraphs of the chisel processes of a Bench-VPN run (crs-2yzn): record with
`perf record`, draw with inferno, and write down why when there are none. scripts/vpn_bench.py
uses it for `run --flame DIR`, a pass apart from the measured one, which perf would slow."""

import re
import shutil
import signal
import subprocess
import tempfile
import time
from pathlib import Path

# Samples per second and the stack bytes each one copies, for unwinding without frame pointers.
FREQUENCY, STACK = "99", "16384"
TOOLS = ("perf", "inferno-collapse-perf", "inferno-flamegraph")


def unavailable():
    """Why no flamegraph can be made here, or None."""
    for tool in TOOLS:
        if not shutil.which(tool):
            return f"{tool} is not installed"
    # perf may be installed and still not run: no package for this kernel, or no permission.
    with tempfile.TemporaryDirectory() as tmp:
        probe = subprocess.run(["perf", "record", "-o", f"{tmp}/probe", "--", "true"],
                               capture_output=True, text=True)
    if probe.returncode != 0:
        return "perf cannot record: " + " ".join(probe.stderr.split())[:200]
    return None


class Recorder:
    """perf record on running processes, one flamegraph each when stopped."""

    def __init__(self, out):
        self.out = Path(out)
        self.out.mkdir(parents=True, exist_ok=True)
        self.running = []

    def start(self, label, pid):
        name = re.sub(r"[^A-Za-z0-9]+", "-", label).strip("-")
        data = self.out / f"{name}.data"
        argv = ["perf", "record", "-F", FREQUENCY, "--call-graph", f"dwarf,{STACK}",
                "-o", str(data), "-p", str(pid)]
        proc = subprocess.Popen(argv, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        # perf writes its file once it is attached.
        deadline = time.time() + 10
        while proc.poll() is None and not data.exists() and time.time() < deadline:
            time.sleep(0.01)
        self.running.append((label, data, proc))

    def stop(self):
        running, self.running = self.running, []
        for _, _, proc in running:
            proc.send_signal(signal.SIGINT)
        for label, data, proc in running:
            try:
                proc.wait(timeout=60)
                draw(label, data)
            except (OSError, subprocess.SubprocessError) as e:
                proc.kill()
                print(f"no flamegraph of {label}: {e}", flush=True)
            data.unlink(missing_ok=True)


def draw(label, data):
    svg = data.with_suffix(".svg")
    with open(svg, "wb") as out:
        script = subprocess.Popen(["perf", "script", "-i", str(data)], stdout=subprocess.PIPE,
                                  stderr=subprocess.DEVNULL)
        folded = subprocess.Popen(["inferno-collapse-perf"], stdin=script.stdout,
                                  stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        script.stdout.close()
        subprocess.run(["inferno-flamegraph", "--title", label], stdin=folded.stdout, stdout=out,
                       stderr=subprocess.DEVNULL, check=True, timeout=300)
        folded.stdout.close()
        script.wait()
        folded.wait()


def note(out, reason=None):
    """DIR/README.md, which the job summary shows: the flamegraphs, or why there are none."""
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    graphs = sorted(p.name for p in out.glob("*.svg") if p.stat().st_size)
    if reason or not graphs:
        text = f"No flamegraphs: {reason or 'no chisel tunnel was profiled'}."
    else:
        text = "Flamegraphs in the vpn-flamegraphs artifact:\n\n" + "\n".join(f"- {g}" for g in graphs)
    (out / "README.md").write_text(text + "\n")
