"""Guard: the Rust API docs build clean, and docs.rs builds chisel_rs with every feature (crs-14d).

- CI runs `cargo doc` with rustdoc warnings denied, so a private intra-doc link, a stray
  footnote or an unclosed HTML tag fails the PR instead of piling up;
- `make doc` runs the same command locally;
- `chisel-rs` asks docs.rs for all features, so the feature-gated `server` and `client`
  modules appear on docs.rs whatever the defaults become.
"""

import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DOC_CMD = "RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --workspace --all-features"


class Rustdoc(unittest.TestCase):
    def test_ci_denies_rustdoc_warnings(self):
        ci = (ROOT / ".github" / "workflows" / "rust.yml").read_text()
        self.assertIn(DOC_CMD, ci)

    def test_make_doc_runs_the_ci_command(self):
        makefile = (ROOT / "Makefile").read_text()
        self.assertIn("\ndoc:\n", makefile)
        self.assertIn(DOC_CMD, makefile)

    def test_docs_rs_builds_chisel_rs_with_all_features(self):
        with open(ROOT / "crates" / "cli" / "Cargo.toml", "rb") as f:
            manifest = tomllib.load(f)
        docs_rs = manifest.get("package", {}).get("metadata", {}).get("docs", {}).get("rs", {})
        self.assertIs(docs_rs.get("all-features"), True)


if __name__ == "__main__":
    unittest.main()
