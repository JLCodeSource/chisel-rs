"""A workspace crate's parsed Cargo.toml, for the tests that pin its features."""

import tomllib

from workflow_jobs import ROOT


def manifest(crate):
    """The manifest of the crate in `crates/<crate>`."""
    with open(ROOT / "crates" / crate / "Cargo.toml", "rb") as f:
        return tomllib.load(f)
