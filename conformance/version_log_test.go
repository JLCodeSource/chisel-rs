package conformance_test

import (
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// serverVersion is what the server binary reports for --version, with Go's
// normalisation (leading "v" trimmed, server_handler.go:117).
func serverVersion(t *testing.T) string {
	t.Helper()
	r := run(t, harness.ServerBin(t), "--version")
	return strings.TrimPrefix(strings.TrimSpace(r.Stdout), "v")
}

// isDevVersion mirrors server_handler.go:118-120: empty or 0.0.0* builds.
func isDevVersion(v string) bool { return v == "" || strings.HasPrefix(v, "0.0.0") }

// reportVersion starts a server, sends a config claiming the given client
// version over a raw SSH peer (the harness controls the "Version" field of the
// config request, so no stamped client binary is needed) and returns the
// server's log once the config has been processed.
func reportVersion(t *testing.T, version string) string {
	t.Helper()
	srv := harness.StartServer(t)
	c := harness.DialSSH(t, srv.Port, "", "")
	if ok, reply := c.TrySendConfigVersion(t, version); !ok {
		t.Fatalf("config rejected: %s\n%s", reply, srv.Logs())
	}
	time.Sleep(300 * time.Millisecond) // let the log pipe drain
	return srv.Logs()
}

const differs = "differs from server version"

// B-110
// conformance:tags viable
func TestVersionMismatchIsLogged(t *testing.T) {
	if isDevVersion(serverVersion(t)) {
		// A dev build never logs a mismatch, so there is nothing to observe on
		// it: fall back to a Go build stamped with a release version. This
		// pins Go's exact text; a stamped Rust server is only exercised when
		// CHISEL_SERVER_BIN points at one (CHISEL_BUILD_VERSION at build time).
		t.Setenv("CHISEL_SERVER_BIN", harness.BuildGoStamped(t, "1.2.3"))
	}
	sv := serverVersion(t)
	const cv = "9.9.9-conformance"
	logs := reportVersion(t, "v"+cv) // the leading v is trimmed from the client side too
	want := fmt.Sprintf("Client version (%s) differs from server version (%s)", cv, sv)
	if !strings.Contains(logs, want) {
		t.Fatalf("server log missing %q:\n%s", want, logs)
	}
}

// B-110
// conformance:tags viable
func TestEqualVersionNotLogged(t *testing.T) {
	sv := serverVersion(t)
	for _, cv := range []string{sv, "v" + sv} {
		if logs := reportVersion(t, cv); strings.Contains(logs, differs) {
			t.Fatalf("client version %q equals server version %q but a mismatch was logged:\n%s", cv, sv, logs)
		}
	}
}

// B-110
// conformance:tags viable
func TestDevClientVersionNotLogged(t *testing.T) {
	for _, cv := range []string{"", "0.0.0", "0.0.0-src", "v0.0.0-dev", "0.0.0-anything"} {
		if logs := reportVersion(t, cv); strings.Contains(logs, differs) {
			t.Fatalf("dev client version %q must not log a mismatch:\n%s", cv, logs)
		}
	}
}

// B-110
// conformance:tags viable
func TestDevServerNeverLogsVersionMismatch(t *testing.T) {
	if sv := serverVersion(t); !isDevVersion(sv) {
		t.Skipf("server %q is a stamped build (see TestVersionMismatchIsLogged)", sv)
	}
	if logs := reportVersion(t, "1.2.3"); strings.Contains(logs, differs) {
		t.Fatalf("dev server must not log a mismatch:\n%s", logs)
	}
}
