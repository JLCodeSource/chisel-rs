"""Slicing a workflow into its steps and `run:` blocks, for the workflow security guards.

Plain text, like workflow_jobs.py: a step is a `- ` list item of a job's `steps:`, and runs up
to the next line indented no deeper than its dash.
"""

import re

STEP_START = re.compile(r"^( *)- (?:uses|name|run|id|if|env|with|shell|working-directory):")


def steps(text):
    """Every step of `text` as its own text (dash line included), in file order."""
    lines = text.split("\n")
    found, i = [], 0
    while i < len(lines):
        m = STEP_START.match(lines[i])
        if not m:
            i += 1
            continue
        dash = len(m.group(1))
        j = i + 1
        while j < len(lines) and (not lines[j].strip() or len(lines[j]) - len(lines[j].lstrip()) > dash):
            j += 1
        found.append("\n".join(lines[i:j]))
        i = j
    return found


def run_blocks(text):
    """The text of every `run:` (its first line's value and the lines indented under it)."""
    lines = text.split("\n")
    blocks = []
    for i, line in enumerate(lines):
        m = re.match(r"^( *)(?:- )?run:(.*)$", line)
        if not m:
            continue
        key = len(m.group(1)) + (2 if line.lstrip().startswith("- ") else 0)
        body = [m.group(2)]
        for nxt in lines[i + 1 :]:
            if nxt.strip() and len(nxt) - len(nxt.lstrip()) <= key:
                break
            body.append(nxt)
        blocks.append("\n".join(body))
    return blocks
