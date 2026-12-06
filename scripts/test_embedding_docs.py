"""Guard: the embedding API is documented, exampled and catalogued (decision 0004, crs-foa).

- `chisel_rs`'s crate docs carry a server + client doctest (cargo test runs it);
- `crates/cli/examples/embed.rs` exists and CI runs it, so it cannot rot;
- the README points embedders at `chisel_rs`;
- docs/behaviour.md has a row for each method of Go's library API (crs-mkj), naming the
  Rust method that stands for it;
- no public item of the client or server crates is `#[doc(hidden)]`, so nothing ships
  undocumented and unchecked by semver-checks (crs-10g.2.4); the fuzzing entry point,
  behind its own feature, is the one exception;
- `chisel_rs::client::vpn` re-exports the VPN API (decision 0007 §9).
"""

import re
import unittest
from pathlib import Path

from workflow_jobs import WORKFLOWS

ROOT = Path(__file__).resolve().parent.parent

# Go's library API (server/server.go, client/client.go, share/settings/users.go) and the
# chisel_rs method each row must name.
GO_API = {
    "server.NewServer": "Server::new",
    "Server.Run": "Server::run",
    "Server.StartContext": "Server::shutdown",
    "Server.Start": "Server::start",
    "Server.Wait": "Server::wait",
    "Server.Close": "Server::close",
    "Server.GetFingerprint": "Server::fingerprint",
    "Server.AddUser": "Server::add_user",
    "Server.DeleteUser": "Server::delete_user",
    "Server.ResetUsers": "Server::reset_users",
    "Users.Del": "Server::delete_user",
    "client.NewClient": "Client::new",
    "Client.Run": "Client::run",
    "Client.Start": "Client::start",
    "Client.Ready": "Client::ready",
    "Client.Wait": "Client::wait",
    "Client.Close": "Client::close",
}


def rows():
    """The catalogue's table rows, as text."""
    text = (ROOT / "docs" / "behaviour.md").read_text()
    return [line for line in text.splitlines() if line.startswith("| B-")]


class EmbeddingDocs(unittest.TestCase):
    def test_crate_docs_carry_a_server_and_client_doctest(self):
        docs = (ROOT / "crates" / "cli" / "src" / "lib.rs").read_text()
        blocks = re.findall(r"//! ```(?:rust)?\n(.*?)//! ```", docs, re.S)
        self.assertTrue(blocks, "no doctest in chisel_rs's crate docs")
        code = "".join(blocks)
        for needle in ("Server::new", "Client::new", ".ready()", "add_user"):
            self.assertIn(needle, code)

    def test_the_example_exists_and_ci_runs_it(self):
        self.assertTrue((ROOT / "crates" / "cli" / "examples" / "embed.rs").is_file())
        ci = (WORKFLOWS / "rust.yml").read_text()
        self.assertIn("cargo run -p chisel-rs --example embed", ci)

    def test_readme_points_embedders_at_the_facade(self):
        readme = (ROOT / "README.md").read_text()
        self.assertIn("chisel_rs::server", readme)
        self.assertIn("chisel_rs::client", readme)

    def test_no_public_item_of_the_handles_is_hidden(self):
        for crate in ("client", "server"):
            for path in sorted((ROOT / "crates" / crate / "src").rglob("*.rs")):
                lines = path.read_text().splitlines()
                for i, line in enumerate(lines):
                    if line.strip() != "#[doc(hidden)]":
                        continue
                    fuzzing = i > 0 and lines[i - 1].strip() == '#[cfg(feature = "fuzzing")]'
                    with self.subTest(file=str(path.relative_to(ROOT)), line=i + 1):
                        self.assertTrue(fuzzing, f"hidden: {lines[i + 1].strip()}")

    def test_the_facade_reexports_the_vpn_api(self):
        lib = (ROOT / "crates" / "cli" / "src" / "lib.rs").read_text()
        client = lib[lib.index("pub mod client {") :]
        self.assertIn("pub mod vpn {", client)
        for name in ("VpnConfig", "VpnSetup", "VpnError", "VpnUpdates", "packet_device", "Route"):
            self.assertIn(name, client)

    def test_behaviour_rows_cover_gos_library_api(self):
        catalogue = rows()
        for go, rust in GO_API.items():
            with self.subTest(go=go):
                hits = [r for r in catalogue if f"`{go}" in r]
                self.assertTrue(hits, f"no behaviour row names `{go}`")
                self.assertTrue(
                    any(f"chisel_rs::{rust.split('::')[0].lower()}::{rust}" in r for r in hits),
                    f"the row for `{go}` does not name chisel_rs::…::{rust}",
                )


if __name__ == "__main__":
    unittest.main()
