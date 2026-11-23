package conformance_test

import (
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// Ported from test/e2e/preconfig_test.go (TestConnCloseBeforeConfig, issue
// #608 bug 2): a peer that completes the SSH handshake and hangs up before
// sending the "config" request must not crash or wedge the server.

// conformance:tags mvp
func TestConnCloseBeforeConfig(t *testing.T) {
	srv := harness.StartServer(t, "--key", "preconfig-test")
	harness.DialSSH(t, srv.Port, "user", "pass").Close()

	// give the handler time to observe the closed request channel,
	// failing fast if a panic appears
	deadline := time.Now().Add(2 * time.Second)
	for time.Now().Before(deadline) {
		if strings.Contains(srv.Logs(), "panic") {
			t.Fatalf("server panicked on pre-config close:\n%s", srv.Logs())
		}
		time.Sleep(50 * time.Millisecond)
	}

	// server must still serve a well-behaved client afterwards
	c := harness.DialSSH(t, srv.Port, "user", "pass")
	defer c.Close()
	c.SendConfig(t, fmt.Sprintf("0.0.0.0:%d:127.0.0.1:80", harness.FreePort(t)))
}
