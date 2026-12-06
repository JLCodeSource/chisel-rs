"""Guard: every [dependencies] entry of a crates/* crate is used by its src/.

Rust 1.100's `cargo::unused_dependencies` lint (which `clippy -D warnings`
turns into an error) flags a dependency only tests use; those belong in
[dev-dependencies]. This check is fast and toolchain-independent.
"""

import re
import tomllib
import unittest
from pathlib import Path

CRATES = Path(__file__).resolve().parent.parent / "crates"


def normal_dependencies(manifest):
    """Names under [dependencies], in either table form (`foo = …` or `[dependencies.foo]`)."""
    with open(manifest, "rb") as f:
        return list(tomllib.load(f).get("dependencies", {}))


def crate_dirs():
    return sorted(p for p in CRATES.iterdir() if (p / "Cargo.toml").is_file())


def source_text(crate):
    files = list((crate / "src").rglob("*.rs")) + list(crate.glob("build.rs"))
    text = "\n".join(f.read_text() for f in files)
    return re.sub(r"//[^\n]*", "", text)  # a mention in a comment is not a use


class ManifestDependencies(unittest.TestCase):
    def test_no_crate_depends_on_chrono(self):
        # RUSTSEC-2026-0543: chrono is unmaintained, with no fixed version (crs-96ql).
        for crate in crate_dirs():
            with self.subTest(crate=crate.name):
                self.assertNotIn("chrono", normal_dependencies(crate / "Cargo.toml"))

    def test_every_dependency_is_used_by_src(self):
        crates = crate_dirs()
        self.assertTrue(crates)
        for crate in crates:
            src = source_text(crate)
            for dep in normal_dependencies(crate / "Cargo.toml"):
                ident = dep.replace("-", "_")
                with self.subTest(crate=crate.name, dep=dep):
                    self.assertRegex(
                        src,
                        rf"\b{ident}\b",
                        f"{crate.name} lists `{dep}` under [dependencies] but "
                        "src/ never uses it; remove it or move it to [dev-dependencies]",
                    )


if __name__ == "__main__":
    unittest.main()
