"""Slicing a GitHub Actions workflow into its parts, for the tests that pin what CI runs.

Plain text slicing, not a YAML parser: the tests assert on the workflow's own wording (comments
included), which a parsed document would lose.
"""

import re
from pathlib import Path

# The repository root and its workflow files, for the tests that read them.
ROOT = Path(__file__).resolve().parent.parent
WORKFLOWS = ROOT / ".github" / "workflows"

def workflow(name):
    """The text of the workflow file `name` (for example `rust.yml`)."""
    return (WORKFLOWS / name).read_text()


JOB_KEY = re.compile(r"(?m)^  ([\w-]+):\n")


def top(text):
    """Everything above `jobs:` (triggers, permissions, concurrency)."""
    return text[: text.index("\njobs:\n")]


def jobs(text):
    """{job id: its text, from its key up to the next job key (or the end)}. By key rather than
    by position, so adding or reordering jobs cannot hand a test the wrong job."""
    body = text[text.index("\njobs:\n") + len("\njobs:\n") :]
    keys = list(JOB_KEY.finditer(body))
    ends = [k.start() for k in keys[1:]] + [len(body)]
    return {k.group(1): body[k.start() : end] for k, end in zip(keys, ends)}


def job(text, name):
    """The `name` job's text, or None if the workflow has no such job."""
    return jobs(text).get(name)


NEEDS = re.compile(r"(?m)^    needs: (\[[^\]]*\]|[\w-]+)$")


def needs(job_text):
    """The job ids a job's `needs:` names (one id or a [list]), in order; [] without one."""
    m = NEEDS.search(job_text)
    if not m:
        return []
    return [n.strip() for n in m.group(1).strip("[]").split(",") if n.strip()]


CONDITION = re.compile(r"(?m)^    if: (.+)$")


def condition(job_text):
    """A job's own `if:` condition (not a step's), or "" if it runs unconditionally."""
    m = CONDITION.search(job_text)
    return m.group(1) if m else ""
