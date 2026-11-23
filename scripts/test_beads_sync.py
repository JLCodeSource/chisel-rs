"""Black-box tests for scripts/beads-sync.

The script is run as a subprocess inside a throwaway git repo. The real `bd`
is replaced by a tiny fake (selected through the BD env var) that keeps its
"database" in a JSONL file, so the orchestration logic is tested without Dolt.
"""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "beads-sync"

FAKE_BD = r'''#!/usr/bin/env python3
import json, os, sys
db = os.environ["FAKE_BD_DB"]

def load(path):
    if not os.path.exists(path):
        return {}
    out = {}
    for line in open(path):
        line = line.strip()
        if line:
            row = json.loads(line)
            out[row["id"]] = row
    return out

args = sys.argv[1:]
if args[0] == "import":
    rows = load(db)
    for i, row in load(args[1]).items():
        if i not in rows or row.get("updated_at", "") >= rows[i].get("updated_at", ""):
            rows[i] = row
    open(db, "w").write("".join(json.dumps(r) + "\n" for r in rows.values()))
elif args[0] == "export":
    rows = load(db)
    open(args[args.index("-o") + 1], "w").write(
        "".join(json.dumps(rows[i]) + "\n" for i in sorted(rows))
    )
else:
    sys.exit("fake bd: unsupported " + " ".join(args))
'''


def bead(bead_id, rev=1):
    return {"id": bead_id, "title": f"{bead_id} v{rev}", "updated_at": f"2026-01-01T00:00:{rev:02d}Z"}


def lines(*beads):
    return "".join(json.dumps(b) + "\n" for b in beads)


class BeadsSyncTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name) / "repo"
        self.root.mkdir()
        fake = Path(tmp.name) / "fake-bd"
        fake.write_text(FAKE_BD)
        fake.chmod(0o755)
        self.env = dict(
            os.environ,
            BD=str(fake),
            FAKE_BD_DB=str(Path(tmp.name) / "db.jsonl"),
            GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.com",
            GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.com",
        )
        self.git("init", "-q")
        (self.root / ".beads" / "inbox").mkdir(parents=True)
        (self.root / ".beads" / "inbox" / ".gitkeep").write_text("")

    def git(self, *args):
        subprocess.run(["git", *args], cwd=self.root, env=self.env, check=True, capture_output=True)

    @property
    def issues(self):
        return self.root / ".beads" / "issues.jsonl"

    def commit_issues(self, *beads):
        self.issues.write_text(lines(*beads))
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "beads")

    def inbox(self, name, *beads):
        (self.root / ".beads" / "inbox" / name).write_text(lines(*beads))

    def run_sync(self):
        res = subprocess.run([sys.executable, str(SCRIPT)], cwd=self.root, env=self.env,
                             capture_output=True, text=True)
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        return res.stdout

    def ids(self):
        rows = (json.loads(line) for line in self.issues.read_text().splitlines() if line)
        return {row["id"]: row for row in rows}

    def test_noop(self):
        self.commit_issues(bead("a"), bead("b"))
        before = self.issues.read_text()
        out = self.run_sync()
        self.assertIn("imported: 0, restored: 0, total: 2", out)
        self.assertEqual(self.issues.read_text(), before)

    def test_inbox_imported_and_deleted(self):
        self.commit_issues(bead("a"))
        self.inbox("crs-x.jsonl", bead("n1"), bead("n2"))
        self.inbox("crs-y.jsonl", bead("n3"))
        out = self.run_sync()
        self.assertIn("imported: 3, restored: 0, total: 4", out)
        self.assertEqual(set(self.ids()), {"a", "n1", "n2", "n3"})
        left = sorted(p.name for p in (self.root / ".beads" / "inbox").iterdir())
        self.assertEqual(left, [".gitkeep"])

    def test_lost_id_restored_from_most_recent_commit(self):
        self.commit_issues(bead("a"), bead("b"), bead("c", 1))
        self.commit_issues(bead("a"), bead("b", 2), bead("c", 2))
        self.commit_issues(bead("a"), bead("b", 2))  # c lost here
        out = self.run_sync()
        self.assertIn("imported: 0, restored: 1, total: 3", out)
        ids = self.ids()
        self.assertEqual(set(ids), {"a", "b", "c"})
        self.assertEqual(ids["c"]["title"], "c v2")
        self.assertEqual(ids["b"]["title"], "b v2")

    def test_repeat_run_is_safe(self):
        self.commit_issues(bead("a"), bead("c"))
        self.commit_issues(bead("a"))
        self.inbox("crs-x.jsonl", bead("n1"))
        self.run_sync()
        first = self.issues.read_text()
        out = self.run_sync()
        self.assertIn("imported: 0, restored: 0, total: 3", out)
        self.assertEqual(self.issues.read_text(), first)

    def test_inbox_bead_already_in_history_is_not_restored_twice(self):
        self.commit_issues(bead("a"), bead("c", 1))
        self.commit_issues(bead("a"))
        self.inbox("crs-x.jsonl", bead("c", 3))  # newer copy arrives via inbox
        out = self.run_sync()
        self.assertIn("restored: 0", out)
        self.assertEqual(self.ids()["c"]["title"], "c v3")


if __name__ == "__main__":
    unittest.main()
