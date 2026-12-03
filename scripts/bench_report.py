"""Shared reading of a Bench report (conformance/cmd/bench's bench.json) for readme-perf and
bench-history: the baseline combo, a metric's median ratio over it, and its better direction."""

REPO = "JLCodeSource/chisel-rs"
BASELINE = "go-go"


def ratio(metric, combo, field="median"):
    """`combo`'s `field` (median, p95, min, max) over the baseline's median; None if missing."""
    base = metric["combos"].get(BASELINE, {}).get("median")
    value = metric["combos"].get(combo, {}).get(field)
    if not base or value is None:
        return None
    return value / base


def better(metric):
    return "↑ higher" if metric.get("higher_better") else "↓ lower"
