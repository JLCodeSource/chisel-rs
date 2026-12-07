"""Guards for publishing the crates to crates.io (bead crs-sf7, docs/publishing.md).

- .github/workflows/crates.yml publishes when a GitHub release is published, or by hand for
  a given tag, only in JLCodeSource/chisel-rs, in the `crates-io` environment, with OIDC and
  write-ish permissions on that job alone. Pull requests that touch it get a dry run.
- scripts/publish-crates does the work: checks the versions against the tag, skips a crate
  whose version is already on crates.io, publishes the rest in dependency order, waits for
  each to show up before the next, and retries HTTP 429 with a capped backoff.

Nothing here talks to crates.io or runs cargo: the API and cargo are faked.
"""

import json
import re
import shutil
import subprocess
import tempfile
import tomllib
import unittest
from pathlib import Path

from script_module import load_script
from workflow_jobs import WORKFLOWS, condition, jobs, top, workflow

ROOT = Path(__file__).resolve().parent.parent
WORKFLOW = WORKFLOWS / "crates.yml"
# The only events that may publish. Anything else (a push, a pull request) only dry-runs.
PUBLISH_EVENTS = "github.event_name == 'release' || github.event_name == 'workflow_dispatch'"
# Pull requests touching these get the packaging dry run (crs-rji). Globs, so a new crate's
# manifest, build script, readme or licence is covered without editing the workflow.
PACKAGING_PATHS = [
    "**/Cargo.toml",
    "Cargo.lock",
    "**/build.rs",
    "**/README.md",
    "**/LICENSE",
    "vendor/russh/**",
    ".github/workflows/crates.yml",
    ".github/workflows/rust.yml",
    "scripts/publish-crates",
]
SCRIPT = ROOT / "scripts" / "publish-crates"

# The publish order: each crate after every workspace crate it depends on, dev-dependencies
# included (crs-yw9o). The tests below spell other orders only where the command shape matters.
ORDER = [
    "chisel-rs-russh",
    "chisel-rs-core",
    "chisel-rs-tunnel",
    "chisel-rs-server",
    "chisel-rs-client",
    "chisel-rs",
]


class ScriptTest(unittest.TestCase):
    """Base for the publish-crates tests: the script, loaded once, and a recording sleep."""

    pc = None

    @classmethod
    def setUpClass(cls):
        if ScriptTest.pc is None:
            ScriptTest.pc = load_script(SCRIPT)

    def setUp(self):
        self.sleeps = []

    def needs_tmp_outside_a_workspace(self):
        """Fixtures live in the temp dir; with a cargo workspace above it, publish-crates
        rightly refuses them (e.g. TMPDIR set inside a checkout)."""
        outer = self.pc.enclosing_workspace(Path(tempfile.gettempdir()) / "probe")
        if outer:
            self.skipTest(f"the temp dir is inside the cargo workspace of {outer}")


def workspace_version():
    with open(ROOT / "Cargo.toml", "rb") as f:
        return tomllib.load(f)["workspace"]["package"]["version"]


class Workflow(unittest.TestCase):
    def setUp(self):
        self.text = WORKFLOW.read_text()
        self.publish = jobs(self.text)["publish"]
        # The dry run, its path filter and the Crates gate moved to rust.yml (crs-n0pf).
        self.rust = workflow("rust.yml")
        self.dry_run = jobs(self.rust)["dry-run"]
        self.top = top(self.text)

    def test_triggers_on_a_published_release_and_by_hand_with_a_tag(self):
        self.assertRegex(self.text, r"release:\n\s+types: \[published\]")
        self.assertRegex(self.text, r"workflow_dispatch:\n\s+inputs:\n\s+tag:")

    def test_pull_requests_touching_packaging_get_a_dry_run(self):
        # Filtered in the `changes` job, so the gate always reports (crs-rgax).
        m = re.search(r"\n          PATHS: '(.*)'\n", jobs(self.rust)["crates-changes"])
        self.assertIsNotNone(m, "pull requests need a paths filter")
        self.assertEqual(sorted(json.loads(m.group(1))), sorted(PACKAGING_PATHS))
        self.assertIn("needs: crates-changes", self.dry_run)
        self.assertIn('publish-crates" --dry-run --root .', self.dry_run)

    def test_every_push_to_main_or_dev_gets_a_dry_run(self):
        # dev takes every merged bead, main only release merges (crs-1zz): both get it.
        # On a push the `changes` job always says run.
        self.assertRegex(top(self.rust), r"\n  push:\n    branches: \[main, dev, master\]\n")
        # It is not filtered on a push: its `changes` job has no BEFORE.
        self.assertNotIn("BEFORE", jobs(self.rust)["crates-changes"])
        guard = condition(self.dry_run)
        # A merge group (GitHub's merge queue, crs-mergequeue) gets it too.
        self.assertEqual(guard, "(github.event_name == 'pull_request' || "
                                "github.event_name == 'push' || "
                                "github.event_name == 'merge_group') && "
                                "needs.crates-changes.outputs.run == 'true'")
        self.assertIn("REF: ${{ github.event.pull_request.head.sha || github.sha }}",
                      self.dry_run)

    def test_dry_runs_never_queue_behind_a_publish(self):
        # A publish may wait for approval in the crates-io environment. The dry runs are in
        # rust.yml, a workflow of their own, so they cannot queue behind it; this workflow
        # has no trigger but a release and a manual run.
        self.assertNotRegex(self.top, r"(?m)^  (push|pull_request|merge_group):")
        self.assertIn("-publish", re.search(r"\n  group: (.+)\n", self.top).group(1))

    def test_workflow_default_permissions_are_read_only(self):
        self.assertRegex(self.top, r"(?m)^permissions:\n  contents: read\n")
        self.assertNotIn("id-token", self.top)

    def test_only_the_publish_job_gets_oidc(self):
        self.assertEqual(self.text.count("id-token: write"), 1)
        self.assertIn("id-token: write", self.publish)
        self.assertNotIn("contents: write", self.text)

    def test_publish_job_only_runs_in_this_repository_for_a_release_or_by_hand(self):
        # An allow-list: a push or a pull request must never reach the publish job.
        guard = condition(self.publish)
        self.assertEqual(guard, f"github.repository == 'JLCodeSource/chisel-rs' && "
                                f"({PUBLISH_EVENTS})")

    def test_publish_job_runs_in_the_crates_io_environment(self):
        self.assertRegex(self.publish, r"\n    environment: crates-io\n")

    @staticmethod
    def layout(job):
        """The checkout steps: from the first actions/checkout to the end of the last one."""
        first = job.index("      - uses: actions/checkout@")
        last = job.rindex("      - uses: actions/checkout@")
        end = re.compile(r"\n      - (?!uses: actions/checkout)").search(job, last).start()
        return job[first:end + 1]

    def test_checks_out_the_tag_over_the_workflow_checkout(self):
        # The script comes from the workflow's own commit and is kept in RUNNER_TEMP; the
        # release tree (which may predate the script, as v0.1.0 does) then replaces the
        # checkout at the workspace root, so no other Cargo.toml sits above it.
        layout = self.layout(self.publish)
        checkouts = re.findall(r"uses: actions/checkout@\S+(?: # \S+)?\n((?:        .*\n)*)", layout)
        self.assertEqual(len(checkouts), 2, checkouts)
        self.assertNotIn("ref:", checkouts[0])
        self.assertIn("ref: ${{ env.REF }}", checkouts[1])
        self.assertIn('cp scripts/publish-crates "$RUNNER_TEMP/publish-crates"', layout)
        self.assertRegex(self.publish, r"REF: refs/tags/\$\{\{ github.event_name == 'release' "
                                       r"&& github.event.release.tag_name \|\| inputs.tag \}\}")

    def test_no_checkout_is_nested_in_another(self):
        # cargo looks for a workspace in every directory above a crate (crs-tve).
        self.assertNotRegex(self.text, r"\n\s+path:")

    def test_dry_run_uses_the_publish_jobs_layout(self):
        # So a layout bug fails on the pull request, not in a real run.
        self.assertEqual(self.layout(self.dry_run), self.layout(self.publish))

    def test_the_tag_is_checked_before_any_checkout(self):
        self.assertLess(self.publish.index("Check the tag"),
                        self.publish.index("actions/checkout"))

    def test_trusted_publishing_with_a_pinned_release_and_a_token_fallback(self):
        self.assertRegex(self.publish, r"uses: rust-lang/crates-io-auth-action@[0-9a-f]{40} # v\d+\.\d+\.\d+\n")
        self.assertIn("secrets.CARGO_REGISTRY_TOKEN", self.publish)
        self.assertIn("steps.auth.outputs.token", self.publish)

    def test_publishes_through_the_script_for_the_tag(self):
        self.assertIn('python3 "$RUNNER_TEMP/publish-crates" --tag "$TAG" --root .', self.publish)

    def test_never_echoes_the_token(self):
        for line in self.text.splitlines():
            if re.search(r"\b(echo|printf)\b", line):
                self.assertNotIn("TOKEN", line.upper().replace("GITHUB_TOKEN", ""), line)


class Fixture:
    """A throwaway workspace laid out like ours, for the version checks."""

    def __init__(self, version="1.2.3", dep_version=None, member_version=None, nested=False):
        self.dir = tempfile.TemporaryDirectory()
        root = Path(self.dir.name)
        if nested:
            root = outer_workspace(root, '[workspace]\nmembers = ["crates/*"]\n')
        dep_version = dep_version or version
        deps = "\n".join(
            f'chisel-{d} = {{ package = "chisel-rs-{d}", version = "{dep_version}", '
            f'path = "crates/{d}" }}'
            for d in ("core", "tunnel", "client", "server")
        )
        (root / "Cargo.toml").write_text(
            '[workspace]\nmembers = ["crates/*"]\nexclude = ["vendor"]\n\n'
            f'[workspace.package]\nversion = "{version}"\n\n'
            f'[workspace.dependencies]\n{deps}\n'
            'russh = { package = "chisel-rs-russh", version = "0.65.4", path = "vendor/russh" }\n'
        )
        for d, name in (("core", "chisel-rs-core"), ("tunnel", "chisel-rs-tunnel"),
                        ("client", "chisel-rs-client"), ("server", "chisel-rs-server"),
                        ("cli", "chisel-rs")):
            (root / "crates" / d).mkdir(parents=True)
            v = ('version = "%s"' % member_version) if (member_version and d == "tunnel") \
                else "version.workspace = true"
            (root / "crates" / d / "Cargo.toml").write_text(
                f'[package]\nname = "{name}"\n{v}\n'
            )
        (root / "vendor" / "russh").mkdir(parents=True)
        (root / "vendor" / "russh" / "Cargo.toml").write_text(
            '[package]\nname = "chisel-rs-russh"\nversion = "0.65.4"\n'
        )
        self.root = root

    def __enter__(self):
        return self.root

    def __exit__(self, *exc):
        self.dir.cleanup()


class Versions(ScriptTest):
    def test_tag_version_strips_the_v(self):
        self.assertEqual(self.pc.tag_version("v0.1.0"), "0.1.0")
        self.assertEqual(self.pc.tag_version("v1.2.3-rc.1"), "1.2.3-rc.1")

    def test_tag_version_refuses_anything_else(self):
        for bad in ("0.1.0", "v1", "vx.y.z", "v1.2.3; rm -rf /", ""):
            with self.assertRaises(ValueError, msg=bad):
                self.pc.tag_version(bad)

    def test_plan_is_the_six_crates_in_dependency_order(self):
        with Fixture() as root:
            plan = self.pc.plan(root, "v1.2.3")
        self.assertEqual([c.name for c in plan], ORDER)
        self.assertEqual([c.version for c in plan], ["0.65.4"] + ["1.2.3"] * 5)
        self.assertEqual(plan[0].args, ["--manifest-path", "vendor/russh/Cargo.toml"])
        self.assertEqual(plan[-1].args, ["-p", "chisel-rs"])

    def test_plan_matches_this_repository(self):
        plan = self.pc.plan(ROOT, "v" + workspace_version())
        self.assertEqual([c.name for c in plan], ORDER)

    def test_plan_publishes_each_crate_after_the_workspace_crates_it_needs(self):
        """cargo publish resolves every dependency that has a version, dev-dependencies
        included, against crates.io, so each crate must follow the ones it names
        (crs-yw9o: client dev-depends on server)."""
        plan = [c.name for c in self.pc.plan(ROOT, "v" + workspace_version())]
        with open(ROOT / "Cargo.toml", "rb") as f:
            shared = tomllib.load(f)["workspace"]["dependencies"]
        ours = {key: spec["package"] for key, spec in shared.items()
                if isinstance(spec, dict) and spec.get("package") in plan}
        for manifest in sorted((ROOT / "crates").glob("*/Cargo.toml")):
            with open(manifest, "rb") as f:
                crate = tomllib.load(f)
            if crate["package"].get("publish") is False:
                continue  # a dev-only crate: never published, so never in the plan
            name = crate["package"]["name"]
            for section in ("dependencies", "dev-dependencies", "build-dependencies"):
                for key in crate.get(section, {}):
                    if key in ours:
                        self.assertLess(
                            plan.index(ours[key]), plan.index(name),
                            f"{name} [{section}] needs {ours[key]} published first")

    def test_plan_refuses_a_tag_that_is_not_the_workspace_version(self):
        with Fixture() as root, self.assertRaisesRegex(self.pc.VersionMismatch, "1.2.4"):
            self.pc.plan(root, "v1.2.4")

    def test_plan_refuses_a_workspace_dependency_out_of_step(self):
        with Fixture(dep_version="1.2.2") as root, \
                self.assertRaisesRegex(self.pc.VersionMismatch, "chisel-rs-core"):
            self.pc.plan(root, "v1.2.3")

    def test_plan_refuses_a_member_with_its_own_version(self):
        with Fixture(member_version="9.9.9") as root, \
                self.assertRaisesRegex(self.pc.VersionMismatch, "chisel-rs-tunnel"):
            self.pc.plan(root, "v1.2.3")

    def test_plan_without_a_tag_still_checks_the_crates_agree(self):
        with Fixture() as root:
            self.assertEqual(len(self.pc.plan(root, None)), 6)
        with Fixture(dep_version="1.2.2") as root, self.assertRaises(self.pc.VersionMismatch):
            self.pc.plan(root, None)


def outer_workspace(top, manifest="[workspace]\n"):
    """Another cargo workspace at top, with an empty release tree directory below it (as a
    tag checked out inside the workflow's checkout, crs-tve, or a worktree inside the main
    clone, crs-4vzw); -> the release tree's root."""
    (top / "Cargo.toml").write_text(manifest)
    root = top / "release"
    root.mkdir()
    return root


class EnclosingWorkspace(ScriptTest):
    """cargo walks up from a crate looking for a workspace that does not exclude it. The
    release tree must have none above it, or chisel-rs-russh (excluded from our workspace)
    is claimed by the outer one and cargo refuses it (crs-tve)."""

    def test_none_above_a_flat_tree(self):
        self.needs_tmp_outside_a_workspace()
        with Fixture() as root:
            self.assertIsNone(self.pc.enclosing_workspace(root))

    def test_finds_the_workspace_above_a_nested_tree(self):
        with Fixture(nested=True) as root:
            self.assertEqual(self.pc.enclosing_workspace(root), root.parent / "Cargo.toml")

    def test_ignores_a_plain_package_above(self):
        self.needs_tmp_outside_a_workspace()
        with Fixture(nested=True) as root:
            (root.parent / "Cargo.toml").write_text('[package]\nname = "x"\nversion = "0.1.0"\n')
            self.assertIsNone(self.pc.enclosing_workspace(root))

    def test_main_refuses_a_nested_tree_before_running_cargo(self):
        with Fixture(nested=True) as root:
            cargo = FakeCargo(FakeApi(), {})
            code = self.pc.main(["--dry-run", "--root", str(root)], root=ROOT,
                                fetch=FakeApi(), run=cargo, sleep=self.sleeps.append)
        self.assertEqual(code, 1)
        self.assertEqual(cargo.commands, [])

    @unittest.skipUnless(shutil.which("cargo"), "needs cargo")
    def test_agrees_with_cargo(self):
        """The guard flags exactly the layout cargo rejects (run 46992726488's error)."""
        self.needs_tmp_outside_a_workspace()
        for nested in (False, True):
            with self.subTest(nested=nested), tempfile.TemporaryDirectory() as tmp:
                root = outer_workspace(Path(tmp)) if nested else Path(tmp)
                crate = root / "vendor" / "dep"
                (crate / "src").mkdir(parents=True)
                (root / "Cargo.toml").write_text('[workspace]\nexclude = ["vendor"]\n')
                (crate / "Cargo.toml").write_text(
                    '[package]\nname = "dep"\nversion = "0.1.0"\nedition = "2021"\n'
                    'description = "x"\nlicense = "MIT"\n')
                (crate / "src" / "lib.rs").write_text("")
                out = subprocess.run(
                    ["cargo", "package", "--list", "--allow-dirty", "--offline",
                     "--manifest-path", "vendor/dep/Cargo.toml"],
                    cwd=root, capture_output=True, text=True)
                cargo_refuses = "believes it's in a workspace when it's not" in out.stderr
                self.assertEqual(cargo_refuses, nested, out.stderr)
                self.assertEqual(self.pc.enclosing_workspace(root) is not None, nested)


class NestedCheckout(ScriptTest):
    """This repository checked out inside another cargo workspace, as a worktree inside the
    main clone is (crs-4vzw): chisel-rs-russh carries its own empty [workspace], so cargo
    stops there instead of walking up to the outer workspace, and the dry run runs."""

    def nested_copy(self, tmp):
        """The manifests of this tree (and russh's sources) under an outer workspace."""
        root = outer_workspace(Path(tmp))
        manifests = [ROOT / "Cargo.toml", ROOT / "Cargo.lock", ROOT / "vendor/russh/Cargo.toml"]
        manifests += sorted(ROOT.glob("crates/*/Cargo.toml"))
        for src in manifests:
            dst = root / src.relative_to(ROOT)
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(src, dst)
        shutil.copytree(ROOT / "vendor/russh/src", root / "vendor/russh/src")
        return root

    def test_main_dry_runs_this_tree_inside_another_workspace(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = self.nested_copy(tmp)
            cargo = FakeCargo(FakeApi(), {})
            code = self.pc.main(["--dry-run", "--root", str(root)], root=ROOT,
                                fetch=FakeApi(), run=cargo, sleep=self.sleeps.append)
        self.assertEqual(code, 0)
        self.assertNotEqual(cargo.commands, [])

    @unittest.skipUnless(shutil.which("cargo"), "needs cargo")
    def test_cargo_accepts_russh_inside_another_workspace(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = self.nested_copy(tmp)
            out = subprocess.run(
                ["cargo", "metadata", "--no-deps", "--offline", "--format-version", "1",
                 "--manifest-path", "vendor/russh/Cargo.toml"],
                cwd=root, capture_output=True, text=True)
        self.assertEqual(out.returncode, 0, out.stderr)


class FakeApi:
    """fetch(url) -> (status, body) answering from a set of published (name, version)."""

    def __init__(self, published=(), rate_limited=0, appear_after=0):
        self.published = set(published)
        self.rate_limited = rate_limited
        self.appear_after = appear_after
        self.pending = {}
        self.urls = []

    def publish(self, name, version):
        self.pending[(name, version)] = self.appear_after

    def __call__(self, url):
        self.urls.append(url)
        if self.rate_limited:
            self.rate_limited -= 1
            return 429, ""
        m = re.fullmatch(r"https://crates\.io/api/v1/crates/([^/]+)/([^/]+)", url)
        key = (m.group(1), m.group(2))
        if key in self.pending:
            if self.pending[key] == 0:
                self.published.add(key)
                del self.pending[key]
            else:
                self.pending[key] -= 1
        return (200, "{}") if key in self.published else (404, "")


class Api(ScriptTest):
    def test_user_agent_names_the_repository_and_no_person(self):
        self.assertIn("github.com/JLCodeSource/chisel-rs", self.pc.USER_AGENT)
        self.assertNotIn("@", self.pc.USER_AGENT)

    def test_is_published(self):
        api = FakeApi(published={("chisel-rs-core", "0.1.0")})
        self.assertTrue(self.pc.is_published("chisel-rs-core", "0.1.0", api))
        self.assertFalse(self.pc.is_published("chisel-rs-core", "0.2.0", api))
        self.assertEqual(api.urls[0], "https://crates.io/api/v1/crates/chisel-rs-core/0.1.0")

    def test_is_published_raises_on_an_unexpected_status(self):
        with self.assertRaises(RuntimeError):
            self.pc.is_published("x", "1.0.0", lambda url: (500, "boom"))

    def test_is_published_retries_429(self):
        api = FakeApi(published={("x", "1.0.0")}, rate_limited=2)
        self.assertTrue(self.pc.is_published("x", "1.0.0", api, sleep=self.sleeps.append))
        self.assertEqual(len(self.sleeps), 2)

    def test_backoff_doubles_and_is_capped(self):
        calls = []

        def call():
            calls.append(1)
            raise self.pc.RateLimited("429")

        with self.assertRaises(self.pc.RateLimited):
            self.pc.with_backoff(call, sleep=self.sleeps.append, attempts=6, base=60, cap=600)
        self.assertEqual(len(calls), 6)
        self.assertEqual(self.sleeps, [60, 120, 240, 480, 600])

    def test_backoff_returns_once_the_call_succeeds(self):
        results = iter([self.pc.RateLimited("429"), "ok"])

        def call():
            r = next(results)
            if isinstance(r, Exception):
                raise r
            return r

        self.assertEqual(self.pc.with_backoff(call, sleep=self.sleeps.append), "ok")
        self.assertEqual(len(self.sleeps), 1)

    def test_wait_until_published_polls_until_it_shows(self):
        api = FakeApi(appear_after=3)
        api.publish("x", "1.0.0")
        self.pc.wait_until_published("x", "1.0.0", api, sleep=self.sleeps.append)
        self.assertEqual(len(api.urls), 4)

    def test_wait_until_published_gives_up(self):
        with self.assertRaises(TimeoutError):
            self.pc.wait_until_published("x", "1.0.0", FakeApi(), sleep=self.sleeps.append,
                                         attempts=5)


class FakeCargo:
    """run(cmd) -> (returncode, output); a real publish lands in the FakeApi."""

    def __init__(self, api, versions, rate_limit_once=()):
        self.api = api
        self.versions = versions
        self.rate_limit_once = set(rate_limit_once)
        self.commands = []
        self.cwds = []

    def __call__(self, cmd, cwd=None):
        self.commands.append(cmd)
        self.cwds.append(cwd)
        name = cmd[cmd.index("-p") + 1] if "-p" in cmd else "chisel-rs-russh"
        if cmd[:2] == ["cargo", "publish"] and "--dry-run" not in cmd:
            if name in self.rate_limit_once:
                self.rate_limit_once.discard(name)
                return 101, ("error: failed to publish to registry at https://crates.io\n"
                             "the remote server responded with an error (status 429 Too Many "
                             "Requests): You have published too many new crates")
            self.api.publish(name, self.versions[name])
        return 0, "ok"


class Main(ScriptTest):
    def setUp(self):
        super().setUp()
        self.version = workspace_version()
        self.versions = {c.name: c.version for c in self.pc.plan(ROOT, "v" + self.version)}

    def run_main(self, argv, api, cargo):
        return self.pc.main(argv, root=ROOT, fetch=api, run=cargo, sleep=self.sleeps.append)

    def test_publishes_every_crate_in_order(self):
        api = FakeApi()
        cargo = FakeCargo(api, self.versions)
        self.assertEqual(self.run_main(["--tag", "v" + self.version], api, cargo), 0)
        self.assertEqual(
            cargo.commands,
            [["cargo", "publish", "--manifest-path", "vendor/russh/Cargo.toml"]]
            + [["cargo", "publish", "-p", name] for name in ORDER[1:]])
        self.assertEqual(api.published, set(self.versions.items()))

    def test_a_rerun_skips_what_is_already_on_crates_io(self):
        api = FakeApi(published={("chisel-rs-russh", self.versions["chisel-rs-russh"]),
                                 ("chisel-rs-core", self.version)})
        cargo = FakeCargo(api, self.versions)
        self.assertEqual(self.run_main(["--tag", "v" + self.version], api, cargo), 0)
        self.assertEqual([c[-1] for c in cargo.commands], ORDER[2:])

    def test_retries_a_rate_limited_publish(self):
        api = FakeApi()
        cargo = FakeCargo(api, self.versions, rate_limit_once={"chisel-rs"})
        self.assertEqual(self.run_main(["--tag", "v" + self.version], api, cargo), 0)
        self.assertEqual([c[-1] for c in cargo.commands].count("chisel-rs"), 2)
        self.assertIn(("chisel-rs", self.version), api.published)

    def test_stops_on_a_failed_publish(self):
        api = FakeApi()

        def cargo(cmd, cwd=None):
            return (101, "error: boom") if cmd[-1] == "chisel-rs-tunnel" else \
                FakeCargo(api, self.versions)(cmd, cwd)

        self.assertEqual(self.run_main(["--tag", "v" + self.version], api, cargo), 1)
        self.assertNotIn(("chisel-rs-client", self.version), api.published)

    def test_cargo_runs_in_the_root(self):
        api = FakeApi()
        cargo = FakeCargo(api, self.versions)
        self.run_main(["--tag", "v" + self.version], api, cargo)
        self.assertEqual(set(cargo.cwds), {ROOT})

    def test_root_option_publishes_another_tree(self):
        self.needs_tmp_outside_a_workspace()
        with Fixture() as other:
            api = FakeApi()
            cargo = FakeCargo(api, {"chisel-rs-russh": "0.65.4",
                                    **{n: "1.2.3" for n in ORDER[1:]}})
            self.assertEqual(self.run_main(["--tag", "v1.2.3", "--root", str(other)],
                                           api, cargo), 0)
            self.assertEqual(len(cargo.commands), 6)
            self.assertEqual(set(cargo.cwds), {other})
            self.assertIn(("chisel-rs", "1.2.3"), api.published)

    def test_root_option_applies_to_the_dry_run(self):
        self.needs_tmp_outside_a_workspace()
        with Fixture() as other:
            cargo = FakeCargo(FakeApi(), self.versions)
            self.assertEqual(self.run_main(["--dry-run", "--root", str(other)],
                                           FakeApi(), cargo), 0)
            self.assertEqual(set(cargo.cwds), {other})

    def test_a_wrong_tag_publishes_nothing(self):
        api = FakeApi()
        cargo = FakeCargo(api, self.versions)
        self.assertEqual(self.run_main(["--tag", "v99.0.0"], api, cargo), 1)
        self.assertEqual(cargo.commands, [])

    def test_a_real_run_needs_a_tag(self):
        with self.assertRaises(SystemExit):
            self.run_main([], FakeApi(), FakeCargo(FakeApi(), self.versions))

    def test_dry_run_never_publishes(self):
        api = FakeApi()
        cargo = FakeCargo(api, self.versions)
        self.assertEqual(self.run_main(["--dry-run"], api, cargo), 0)
        self.assertEqual(cargo.commands, [
            ["cargo", "publish", "--dry-run", "--allow-dirty",
             "--manifest-path", "vendor/russh/Cargo.toml"],
            ["cargo", "package", "--allow-dirty",
             "--config", 'patch.crates-io.chisel-rs-russh.path="vendor/russh"',
             "--config", 'patch.crates-io.chisel-rs-core.path="crates/core"',
             "--config", 'patch.crates-io.chisel-rs-tunnel.path="crates/tunnel"',
             "--config", 'patch.crates-io.chisel-rs-server.path="crates/server"',
             "--config", 'patch.crates-io.chisel-rs-client.path="crates/client"',
             "-p", "chisel-rs-core", "-p", "chisel-rs-tunnel", "-p", "chisel-rs-server",
             "-p", "chisel-rs-client", "-p", "chisel-rs"],
        ])
        self.assertEqual(api.published, set())

    # crs-7w8: verifying a packaged crate resolves its workspace dependencies as crates.io
    # ones. cargo normally overlays the crates it just packaged, but a crate of the same
    # version on crates.io (v0.1.0's code) was picked instead on one machine, so the dry
    # run checked old code. Every workspace crate is patched onto its local path, and a
    # run whose cargo output still shows one taken from crates.io fails.
    def test_dry_run_fails_if_cargo_took_a_workspace_crate_from_crates_io(self):
        api = FakeApi()
        cargo = FakeCargo(api, self.versions)
        real = cargo.__call__

        def shadowed(cmd, cwd=None):
            code, out = real(cmd, cwd)
            if cmd[:2] == ["cargo", "package"]:
                out = "  Downloaded chisel-rs-core v0.1.0\n   Compiling chisel-rs-core v0.1.0\n"
            return code, out

        self.assertEqual(self.run_main(["--dry-run"], api, shadowed), 1)


if __name__ == "__main__":
    unittest.main()
