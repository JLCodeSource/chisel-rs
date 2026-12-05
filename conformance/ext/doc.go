// Package ext is the chisel-rs extension suite (decision 0005 §6): black-box tests of what
// chisel-rs does with --extended, run by `make ratchet-ext` (EXT=1) and gated by
// conformance/expectations/ext/<combo>.txt. The parity suite (package conformance_test, one
// directory up) never passes --extended; this one tests nothing else.
//
// # Writing a test
//
// Only in this lane does the matrix tell the tests which side is chisel-rs, through
// CHISEL_CLIENT_IMPL and CHISEL_SERVER_IMPL ("go" or "rust"). Go chisel rejects --extended
// and every extension flag, so a test passes them only to a Rust side:
//
//   - Start with harness.RequireCombo(t, client, server) to name the one combo a test
//     applies to (for example "rust", "go" for a chisel-rs client against Go chisel). It
//     skips everywhere else, and a skipped test is not listed.
//   - Build each side's flags with harness.Extended(impl, flags...), which adds --extended
//     (and keeps the extension flags) only when impl is "rust": harness.StartServer(t,
//     harness.Extended(harness.ServerImpl(), "--extension-domain", Domain)...) for the
//     server, and srv.Via(harness.Extended(harness.ClientImpl(), "-v")...) for its clients.
//   - Use Domain for --extension-domain: the tests' wire-name domain (0005 §4).
//   - Name tests by what they cover: TestExt<Name>… for an extension (rust-rust), and
//     TestExtFallback<Name>… for a Rust side with the extension against a plain Go peer
//     (rust-go, go-rust): the compatible-mode log line, plain tunnels still working, a
//     feature that needs the extension failing clearly, and nothing of it reaching the Go
//     peer.
//   - Add the test name to conformance/expectations/ext/<combo>.txt for the combo it
//     applies to, in sorted position (or run `EXT=1 make ratchet-update`). go-go.txt stays
//     empty: no extension test applies without a chisel-rs side.
//
// Shared helpers for extension tests belong in conformance/harness, next to RequireCombo.
package ext

// Domain is the wire-name domain the extension tests use (decision 0005 §4).
const Domain = "jlcodesource.github.io"
