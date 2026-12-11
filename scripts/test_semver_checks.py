"""Guard: CI runs `cargo semver-checks` on the `chisel-rs` library API (decision 0004 section 6, crs-246).

- `chisel-rs` is the one crate with a stable API, but nearly all of it is re-exported
  (`chisel_rs::server::Server` is `chisel_server::Server`). cargo-semver-checks reads rustdoc
  JSON, which describes only a crate's own items, so a method removed from a re-exported type
  passes a check of `chisel-rs` alone. The crates whose types `chisel_rs` re-exports are
  therefore checked too. They still have no stable API of their own; an item the check flags
  that is not part of the `chisel_rs` API is made `#[doc(hidden)]` or `pub(crate)`;
- `chisel-rs-tunnel` and the russh fork are not checked: nothing of theirs is re-exported;
- the baseline is each crate's last release on crates.io (cargo-semver-checks' default), so
  within 0.2.x a breaking change fails until the version says 0.3;
- the tool version is pinned, so a new lint release cannot fail an unrelated pull request;
- it runs on pull requests to `dev` and `main` and on pushes to them, when Rust code or
  manifests change;
- docs/publishing.md gives the same command and says why the internal crates are in it.
"""

import re
import tomllib
import unittest

from workflow_jobs import ROOT, WORKFLOWS, job, jobs, top

WORKFLOW = WORKFLOWS / "rust.yml"
PATHS = '["crates/**", "vendor/**", "Cargo.toml", "Cargo.lock", ".github/workflows/rust.yml"]'
CORE_LIB = ROOT / "crates" / "core" / "src" / "lib.rs"
CHISEL_RS_LIB = ROOT / "crates" / "cli" / "src" / "lib.rs"
# A top-level item with the attribute and doc lines just above it.
ITEM = re.compile(
    r"(?m)((?:^(?:#\[.*\]|///.*)\n)*)^pub (?:mod|struct|enum|(?:async )?fn|const|static|trait|type) (\w+)"
)


def top_level_items(text):
    """{name: its attribute and doc lines} for each top-level `pub` item in `text`."""
    return {m.group(2): m.group(1) for m in ITEM.finditer(text)}


def module_items(path):
    """`top_level_items` of the module at `path`, and the items it re-exports from its own
    submodules, each with the lines of its definition there."""
    text = path.read_text()
    items = top_level_items(text)
    for sub, names in re.findall(r"(?m)^pub use (\w+)::(\{[^}]*\}|\w+);", text):
        defined = module_items(path.with_suffix("") / f"{sub}.rs")
        items |= {name: defined[name] for name in names_in(names)}
    return items


def hidden(attributes):
    return "#[doc(hidden)]" in attributes


def re_exported_packages():
    """The crates.io names of the crates whose items chisel_rs re-exports: each
    `pub use chisel_x::` in crates/cli/src/lib.rs, through the workspace dependency that
    renames the package (`chisel-server = { package = "chisel-rs-server", … }`)."""
    with open(ROOT / "Cargo.toml", "rb") as f:
        deps = tomllib.load(f)["workspace"]["dependencies"]
    packages = {
        key.replace("-", "_"): dep["package"]
        for key, dep in deps.items()
        if isinstance(dep, dict) and "package" in dep
    }
    return {packages[name] for name in re.findall(r"pub use (\w+)::", CHISEL_RS_LIB.read_text())}


def names_in(group):
    """The names in a `{A, B}` list (or `A, B`, or a single name)."""
    return {n.strip() for n in group.strip("{}").split(",") if n.strip()}


def workflow():
    return WORKFLOW.read_text()


def commands():
    """The `cargo semver-checks` command lines the job runs."""
    return re.findall(r"(?m)^\s+(?:- )?run: (cargo semver-checks.*)$", job(workflow(), "semver-checks"))


class SemverChecks(unittest.TestCase):
    def test_runs_on_pull_requests_and_pushes_to_dev_and_main(self):
        triggers = top(workflow())
        # Pushes and pull requests filter the same paths in a job, so the gate always reports
        # (crs-rgax); a push's filter is taken from the event's `before` (crs-n0pf).
        self.assertIn("  push:\n    branches: [main, dev, master]\n", triggers)
        self.assertIn("  pull_request:\n", triggers)
        changes = jobs(workflow())["semver-changes"]
        self.assertIn(f"          PATHS: '{PATHS}'\n", changes)
        self.assertIn("BEFORE: ${{ github.event.before }}", changes)

    def test_pins_the_cargo_semver_checks_version(self):
        self.assertRegex(job(workflow(), "semver-checks"), r"tool: cargo-semver-checks@\d+\.\d+\.\d+\n")

    def test_checks_chisel_rs_and_the_crates_it_re_exports(self):
        # Once with the default features, once with all of them (the additive `vpn` feature
        # of crs-10g.3 is off by default): the same crates each time.
        self.assertEqual(len(commands()), 2, commands())
        for command in commands():
            with self.subTest(command=command):
                packages = re.findall(r"--package (\S+)", command)
                self.assertEqual(packages[0], "chisel-rs")
                self.assertEqual(sorted(packages[1:]), sorted(re_exported_packages()))

    def test_checks_the_additive_features_on_and_off(self):
        on = [c for c in commands() if "--all-features" in c]
        self.assertEqual(len(on), 1, commands())
        self.assertEqual(len(commands()) - len(on), 1, "one run with the default features")

    def test_checks_against_crates_io_only(self):
        text = job(workflow(), "semver-checks")
        for forbidden in ("--workspace", "--baseline-rev", "--baseline-root", "--baseline-version"):
            with self.subTest(flag=forbidden):
                self.assertNotIn(forbidden, text)

    def test_publishing_docs_describe_the_check(self):
        docs = (ROOT / "docs" / "publishing.md").read_text()
        self.assertIn(commands()[0], docs)
        self.assertIn(".github/workflows/rust.yml", docs)
        for phrase in (
            "re-exports",
            "no stable API of their own",
            "`#[doc(hidden)]`",
            "`pub(crate)`",
            "`chisel-rs-core` is checked for its `log` module only",
        ):
            with self.subTest(phrase=phrase):
                self.assertIn(phrase, docs)


def core_re_exports():
    """{module: names} for each `pub use chisel_core::<module>::…` in chisel_rs's lib.rs,
    with a `{A, B}` list or a single name. A nested module is keyed `ext::policy`."""
    found = {}
    for module, names in re.findall(
        r"pub use chisel_core::((?:\w+::)*\w+)::(\{[^}]*\}|\w+);", CHISEL_RS_LIB.read_text()
    ):
        found.setdefault(module, set()).update(names_in(names))
    return found


def core_module(module):
    """The file of chisel_core's `module`."""
    return CORE_LIB.parent / f"{module.replace('::', '/')}.rs"


class CoreVisibility(unittest.TestCase):
    """cargo-semver-checks skips `#[doc(hidden)]` items, and the rest of chisel_core is hidden.
    So each chisel_core module that chisel_rs re-exports from must be visible, its re-exported
    items visible, and its other `pub` items hidden: the check then covers exactly the API
    chisel_rs shows (`log`; `extensions`, decision 0005 §7)."""

    def test_re_exports_include_log_and_extensions(self):
        self.assertLessEqual({"log", "extensions"}, set(core_re_exports()))

    def test_re_exported_modules_are_visible(self):
        for module in core_re_exports():
            with self.subTest(module=module):
                parent, _, name = module.rpartition("::")
                outer = core_module(parent) if parent else CORE_LIB
                self.assertFalse(hidden(module_items(outer)[name]))

    def test_only_the_re_exported_items_are_visible(self):
        exports = core_re_exports()
        for module, names in exports.items():
            items = module_items(core_module(module))
            # A nested module chisel_rs re-exports from is API of its parent too.
            nested = {m.rpartition("::")[2] for m in exports if m.rpartition("::")[0] == module}
            re_exported = names | nested
            self.assertLessEqual(re_exported, set(items), module)
            for name, attributes in items.items():
                with self.subTest(module=module, item=name):
                    self.assertEqual(hidden(attributes), name not in re_exported)


PIN = ROOT / "crates" / "cli" / "tests" / "reexports.rs"


NESTED = r"(?ms)^    pub mod (\w+) \{\n(.*?)^    \}"


def chisel_rs_modules():
    """{module: {crate: names}} for each `pub use <crate>::…::{A, B};` (or a single name)
    inside a `pub mod` block of chisel_rs's lib.rs. A `pub mod` nested in one, such as
    `client::vpn`, is a module of its own, keyed `<module>::<nested>`."""
    found = {}

    def collect(module, body):
        for crate, names in re.findall(r"pub use (\w+)(?:::\w+)*::(\{[^}]*\}|\w+);", body):
            found.setdefault(module, {}).setdefault(crate, set()).update(names_in(names))

    for module, body in re.findall(r"(?ms)^pub mod (\w+) \{\n(.*?)^\}", CHISEL_RS_LIB.read_text()):
        for nested, inner in re.findall(NESTED, body):
            collect(f"{module}::{nested}", inner)
        collect(module, re.sub(NESTED, "", body))
    return found


def module_names(module):
    return set().union(*chisel_rs_modules()[module].values())


def nested_modules(module):
    """The modules nested in chisel_rs's `module`, by their own name."""
    prefix = f"{module}::"
    return {m[len(prefix) :] for m in chisel_rs_modules() if m.startswith(prefix)}


class ReExportVisibility(unittest.TestCase):
    """Everything visible in the crates chisel_rs re-exports from is chisel_rs API, and
    crates/cli/tests/reexports.rs pins every re-exported name (crs-t7mm, crs-o1lp)."""

    def test_the_pin_names_every_re_export(self):
        # A module may have a `pins!` line for its types and a `pin_fns!` line for its
        # functions.
        pinned = {}
        for module, names in re.findall(r"chisel_rs::([\w:]+) => ([\w, ]+)", PIN.read_text()):
            pinned.setdefault(module, set()).update(names_in(names))
        self.assertEqual(set(pinned), set(chisel_rs_modules()))
        for module, names in pinned.items():
            with self.subTest(module=module):
                self.assertEqual(names, module_names(module))

    def test_server_and_client_show_only_what_chisel_rs_re_exports(self):
        for crate, module in (("server", "server"), ("client", "client")):
            text = (ROOT / "crates" / crate / "src" / "lib.rs").read_text()
            visible = {name for name, attrs in top_level_items(text).items() if not hidden(attrs)}
            for names in re.findall(r"(?m)^pub use [\w:]*?(\{[^}]*\}|\w+);", text):
                visible.update(names_in(names))
            with self.subTest(crate=crate):
                self.assertEqual(visible, module_names(module) | nested_modules(module))
            # A nested module is the crate's module of that name, shown whole.
            for nested in nested_modules(module):
                text = (ROOT / "crates" / crate / "src" / f"{nested}.rs").read_text()
                items = top_level_items(text)
                shown = {name for name, attrs in items.items() if not hidden(attrs)}
                # A name the module re-exports from a private submodule (the Linux TUN
                # adapter of client::vpn, crs-10g.4) is shown too.
                for names in re.findall(r"(?m)^pub use [\w:]*?(\{[^}]*\}|\w+);", text):
                    shown.update(names_in(names))
                with self.subTest(crate=crate, module=nested):
                    self.assertEqual(shown, module_names(f"{module}::{nested}"))

    def test_workspace_is_in_the_0_3_cycle(self):
        # The Semver job compares with the newest release on crates.io, 0.2.0. The 0.3 cycle
        # takes breaking changes (the hidden log macros), which that job refuses at 0.2.x.
        text = (ROOT / "Cargo.toml").read_text()
        version = re.search(r'(?m)^version = "(\d+)\.(\d+)\.\d+(?:-[0-9A-Za-z.-]+)?"', text).groups()
        self.assertGreaterEqual(tuple(map(int, version)), (0, 3))

    def test_core_exports_only_the_macros_0_2_0_shipped_and_hides_them(self):
        # log_info! and log_debug! were visible in 0.2.0, so no new exported macro; the 0.3
        # cycle hides them (#[doc(hidden)]), which is a break only the version bump allows.
        exported, hidden = set(), set()
        for path in (CORE_LIB.parent).rglob("*.rs"):
            text = path.read_text()
            exported.update(re.findall(r"#\[macro_export\]\nmacro_rules! (\w+)", text))
            hidden.update(
                re.findall(r"#\[doc\(hidden\)\]\n#\[macro_export\]\nmacro_rules! (\w+)", text)
            )
        self.assertEqual(exported, {"log_info", "log_debug"})
        self.assertEqual(hidden, exported, "exported macros must be #[doc(hidden)]")


if __name__ == "__main__":
    unittest.main()
