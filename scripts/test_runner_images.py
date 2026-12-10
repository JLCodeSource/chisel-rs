"""Guard: no job runs on a moving Ubuntu label (crs-b35z).

`ubuntu-latest` moves to a new release whenever GitHub decides. When it became ubuntu-26.04,
its apt sources listed no Ubuntu repository and the v0.4.0 musl release build failed on
`apt-get install musl-tools`. Every job names its image, so a move is a reviewed change here.
"""

import unittest

from workflow_jobs import all_workflows

MOVING_LABEL = "ubuntu-latest"


def moving_labels(text):
    """The numbers of the lines of `text` that use the moving label (comments aside): in
    `runs-on:` itself, or in a matrix list that `runs-on:` reads."""
    return [
        number
        for number, line in enumerate(text.split("\n"), 1)
        if MOVING_LABEL in line.split("#")[0]
    ]


class RunnerImages(unittest.TestCase):
    def test_no_workflow_runs_on_ubuntu_latest(self):
        found = [
            f"{path.name}:{number}"
            for path in all_workflows()
            for number in moving_labels(path.read_text())
        ]
        self.assertEqual(found, [], f"{MOVING_LABEL} moves under us; name an image (ubuntu-24.04)")

    def test_a_matrix_list_counts_and_a_comment_does_not(self):
        text = "# not ubuntu-latest\n        platform: [ubuntu-latest, macos-latest]\n"
        self.assertEqual(moving_labels(text), [2])


if __name__ == "__main__":
    unittest.main()
