package harness

import (
	"os"
	"testing"
)

// For the extension suite (conformance/ext, decision 0005 §6) only: the parity suite stays
// implementation-blind, which the ratchet's TestParitySuiteNeverReadsTheImplementation checks.

// ClientImpl is the client's implementation, "go" or "rust": CHISEL_CLIENT_IMPL, which only
// the extension lane (EXT=1) sets. Empty elsewhere.
func ClientImpl() string { return os.Getenv("CHISEL_CLIENT_IMPL") }

// ServerImpl is the server's implementation, like ClientImpl.
func ServerImpl() string { return os.Getenv("CHISEL_SERVER_IMPL") }

// RequireCombo skips the test unless the client is client and the server is server ("go"
// or "rust"), as the extension lane reports them; outside that lane it always skips.
func RequireCombo(t testing.TB, client, server string) {
	t.Helper()
	if ClientImpl() == "" || ServerImpl() == "" {
		t.Skip("extension lane only: run with EXT=1 (make ratchet-ext)")
	}
	if ClientImpl() != client || ServerImpl() != server {
		t.Skipf("applies to %s-%s only", client, server)
	}
}

// RequireClient skips the test unless the client is client ("go" or "rust"), whatever the
// server: for a client feature any chisel server takes, such as a chain (decision 0012).
// Outside the extension lane it always skips.
func RequireClient(t testing.TB, client string) {
	t.Helper()
	RequireCombo(t, client, ServerImpl())
}

// Extended returns flags with --extended in front when impl is "rust", and flags alone for
// Go chisel, which knows neither --extended nor any extension flag.
func Extended(impl string, flags ...string) []string {
	if impl != "rust" {
		return flags
	}
	return append([]string{"--extended"}, flags...)
}
