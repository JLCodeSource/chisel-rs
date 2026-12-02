"""Guards for publishing the crates to crates.io (bead crs-sf7, docs/publishing.md).

- .github/workflows/crates.yml publishes when a GitHub release is published, or by hand for
  a given tag, only in JLCodeSource/chisel-rs, in the `crates-io` environment, with OIDC and
  write-ish permissions on that job alone. Pull requests that touch it get a dry run.
- scripts/publish-crates does the work: checks the versions against the tag, skips a crate
  whose version is already on crates.io, publishes the rest in dependency order, waits for
  each to show up before the next, and retries HTTP 429 with a capped backoff.

Nothing here talks to crates.io or runs cargo: the API and cargo are faked.
"""

import importlib.machinery
import importlib.util
import re
import tempfile
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WORKFLOW = ROOT / ".github" / "workflows" / "crates.yml"
SCRIPT = ROOT / "scripts" / "publish-crates"

ORDER = [
    "chisel-rs-russh",
    "chisel-rs-core",
    "chisel-rs-tunnel",
    "chisel-rs-client",
    "chisel-rs-server",
    "chisel-rs",
]


def load_script():
    loader = importlib.machinery.SourceFileLoader("publish_crates", str(SCRIPT))
    spec = importlib.util.spec_from_loader("publish_crates", loader)
    module = importlib.util.module_from_spec(spec)
    loader.exec_module(module)
    return module


def workspace_version():
    with open(ROOT / "Cargo.toml", "rb") as f:
        return tomllib.load(f)["workspace"]["package"]["version"]


class Workflow(unittest.TestCase):
    def setUp(self):
        self.text = WORKFLOW.read_text()
        # The publish job: from its key to the end of the file.
        start = self.text.index("\n  publish:\n")
        self.publish = self.text[start:]
        self.top = self.text[: self.text.index("\njobs:\n")]

    def test_triggers_on_a_published_release_and_by_hand_with_a_tag(self):
        self.assertRegex(self.text, r"release:\n\s+types: \[published\]")
        self.assertRegex(self.text, r"workflow_dispatch:\n\s+inputs:\n\s+tag:")

    def test_pull_requests_touching_it_get_a_dry_run(self):
        self.assertRegex(self.text, r"pull_request:\n\s+paths:")
        self.assertIn(".github/workflows/crates.yml", self.text)
        self.assertIn("scripts/publish-crates", self.text)
        self.assertIn("scripts/publish-crates --dry-run", self.text)

    def test_workflow_default_permissions_are_read_only(self):
        self.assertRegex(self.top, r"(?m)^permissions:\n  contents: read\n")
        self.assertNotIn("id-token", self.top)

    def test_only_the_publish_job_gets_oidc(self):
        self.assertEqual(self.text.count("id-token: write"), 1)
        self.assertIn("id-token: write", self.publish)
        self.assertNotIn("contents: write", self.text)

    def test_publish_job_only_runs_in_this_repository_and_never_on_pull_requests(self):
        guard = re.search(r"\n    if: (.+)\n", self.publish).group(1)
        self.assertIn("github.repository == 'JLCodeSource/chisel-rs'", guard)
        self.assertIn("github.event_name != 'pull_request'", guard)

    def test_publish_job_runs_in_the_crates_io_environment(self):
        self.assertRegex(self.publish, r"\n    environment: crates-io\n")

    def test_checks_out_the_tag_into_its_own_path(self):
        # The script comes from the workflow's own commit; the tag's tree (which may predate
        # the script, as v0.1.0 does) is checked out beside it and only published from.
        checkouts = re.findall(r"uses: actions/checkout@\S+\n((?:        .*\n)*)", self.publish)
        self.assertEqual(len(checkouts), 2, checkouts)
        self.assertNotIn("ref:", checkouts[0])
        self.assertIn("ref: refs/tags/${{ env.TAG }}", checkouts[1])
        self.assertIn("path: release", checkouts[1])
        self.assertIn("github.event.release.tag_name", self.publish)
        self.assertIn("inputs.tag", self.publish)

    def test_the_tag_is_checked_before_any_checkout(self):
        self.assertLess(self.publish.index("Check the tag"),
                        self.publish.index("actions/checkout"))

    def test_trusted_publishing_with_a_pinned_release_and_a_token_fallback(self):
        self.assertRegex(self.publish, r"uses: rust-lang/crates-io-auth-action@v\d+\.\d+\.\d+\n")
        self.assertIn("secrets.CARGO_REGISTRY_TOKEN", self.publish)
        self.assertIn("steps.auth.outputs.token", self.publish)

    def test_publishes_through_the_script_for_the_tag(self):
        self.assertIn('scripts/publish-crates --tag "$TAG" --root release', self.publish)

    def test_never_echoes_the_token(self):
        for line in self.text.splitlines():
            if re.search(r"\b(echo|printf)\b", line):
                self.assertNotIn("TOKEN", line.upper().replace("GITHUB_TOKEN", ""), line)


class Fixture:
    """A throwaway workspace laid out like ours, for the version checks."""

    def __init__(self, version="1.2.3", dep_version=None, member_version=None):
        self.dir = tempfile.TemporaryDirectory()
        root = Path(self.dir.name)
        dep_version = dep_version or version
        deps = "\n".join(
            f'chisel-{d} = {{ package = "chisel-rs-{d}", version = "{dep_version}", '
            f'path = "crates/{d}" }}'
            for d in ("core", "tunnel", "client", "server")
        )
        (root / "Cargo.toml").write_text(
            '[workspace]\nmembers = ["crates/*"]\n\n'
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


class Versions(unittest.TestCase):
    def setUp(self):
        self.pc = load_script()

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


class Api(unittest.TestCase):
    def setUp(self):
        self.pc = load_script()
        self.sleeps = []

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


class Main(unittest.TestCase):
    def setUp(self):
        self.pc = load_script()
        self.sleeps = []
        self.version = workspace_version()
        self.versions = {c.name: c.version for c in self.pc.plan(ROOT, "v" + self.version)}

    def run_main(self, argv, api, cargo):
        return self.pc.main(argv, root=ROOT, fetch=api, run=cargo, sleep=self.sleeps.append)

    def test_publishes_every_crate_in_order(self):
        api = FakeApi()
        cargo = FakeCargo(api, self.versions)
        self.assertEqual(self.run_main(["--tag", "v" + self.version], api, cargo), 0)
        self.assertEqual(cargo.commands, [
            ["cargo", "publish", "--manifest-path", "vendor/russh/Cargo.toml"],
            ["cargo", "publish", "-p", "chisel-rs-core"],
            ["cargo", "publish", "-p", "chisel-rs-tunnel"],
            ["cargo", "publish", "-p", "chisel-rs-client"],
            ["cargo", "publish", "-p", "chisel-rs-server"],
            ["cargo", "publish", "-p", "chisel-rs"],
        ])
        self.assertEqual(api.published, set(self.versions.items()))

    def test_a_rerun_skips_what_is_already_on_crates_io(self):
        api = FakeApi(published={("chisel-rs-russh", self.versions["chisel-rs-russh"]),
                                 ("chisel-rs-core", self.version)})
        cargo = FakeCargo(api, self.versions)
        self.assertEqual(self.run_main(["--tag", "v" + self.version], api, cargo), 0)
        self.assertEqual([c[-1] for c in cargo.commands],
                         ["chisel-rs-tunnel", "chisel-rs-client", "chisel-rs-server",
                          "chisel-rs"])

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
             "-p", "chisel-rs-core", "-p", "chisel-rs-tunnel", "-p", "chisel-rs-client",
             "-p", "chisel-rs-server", "-p", "chisel-rs"],
        ])
        self.assertEqual(api.published, set())


if __name__ == "__main__":
    unittest.main()
