package conformance_test

import (
	"fmt"
	"os"
	"path/filepath"
	"syscall"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// Real defaults of the timing environment variables and the server port,
// slow lane only (docs/slow-lane.md). The fast tests in env_waits_test.go,
// env_timeouts_test.go and server_flags_test.go prove each mechanism with a
// short override; these pin the value used when nothing is set.

// With no SSH connection yet, a local connection is dropped after the default
// CHISEL_SSH_WAIT of 35s (B-137, B-160; share/tunnel/tunnel.go:127).
//
// conformance:tags viable
func TestSlowSSHWaitDefaultIs35s(t *testing.T) {
	harness.RequireSlow(t)
	silent := harness.StartSilentListener(t) // the tunnel never comes up
	local := harness.FreePort(t)
	harness.Spawn(t, harness.Cmd{
		Bin:  harness.ClientBin(t),
		Args: []string{"client", fmt.Sprintf("127.0.0.1:%d", silent), fmt.Sprintf("127.0.0.1:%d:127.0.0.1:1", local)},
	})
	harness.WaitPort(t, fmt.Sprintf("127.0.0.1:%d", local), harness.PortWait)
	assertClosedBetween(t, "local connection", 30*time.Second, dialUntilClosed(t, local, 45*time.Second))
}

// A udpsocks client that never completes its SOCKS handshake is cut off after
// the default CHISEL_DIAL_TIMEOUT of 30s (B-162; share/tunnel/socks_proxy.go:179).
//
// conformance:tags viable
func TestSlowDialTimeoutDefaultIs30s(t *testing.T) {
	harness.RequireSlow(t)
	srv := harness.StartServer(t, "--socks5")
	local := harness.FreePort(t)
	harness.StartClient(t, srv, fmt.Sprintf("127.0.0.1:%d:udpsocks", local))
	harness.WaitPort(t, fmt.Sprintf("127.0.0.1:%d", local), harness.PortWait)
	assertClosedBetween(t, "stalled SOCKS handshake", 25*time.Second, dialUntilClosed(t, local, 40*time.Second))
}

// The server closes an SSH connection that sends no config request after the
// default CHISEL_CONFIG_TIMEOUT of 10s (B-109, B-159;
// server/server_handler.go:89).
//
// conformance:tags viable
func TestSlowConfigTimeoutDefaultIs10s(t *testing.T) {
	harness.RequireSlow(t)
	srv := harness.StartServer(t)
	c := harness.DialSSH(t, srv.Port, "", "")
	start := time.Now()
	done := make(chan time.Duration, 1)
	go func() { c.Wait(); done <- time.Since(start) }()
	select {
	case d := <-done:
		assertClosedBetween(t, "config-less connection", 8*time.Second, d)
	case <-time.After(15 * time.Second):
		t.Fatalf("server kept a config-less connection open for 15s; the default CHISEL_CONFIG_TIMEOUT is 10s:\n%s", srv.Logs())
	}
}

// With neither --port nor $PORT the server listens on 8080 (B-021;
// main.go:192-197). 8080 is a fixed port: the test binds it on 127.0.0.2
// (HOST, B-152) so a local service on 127.0.0.1:8080 does not get in the
// way, and holds a lock file so the combos, which run concurrently, take
// turns.
//
// conformance:tags viable
func TestSlowServerDefaultPortIs8080(t *testing.T) {
	harness.RequireSlow(t)
	lockFixedPort(t, "8080")
	p := serverProc(t, []string{"PORT=", "HOST=127.0.0.2"})
	p.WaitLog(t, "Listening on http://127.0.0.2:8080", 10*time.Second)
	harness.WaitPort(t, "127.0.0.2:8080", harness.PortWait)
}

// assertClosedBetween fails if what was closed after less than min: the
// upper bound is the caller's read or wait limit.
func assertClosedBetween(t *testing.T, what string, min, took time.Duration) {
	t.Helper()
	if took < min {
		t.Fatalf("%s closed after %s, before the default (want at least %s)", what, took.Round(time.Millisecond), min)
	}
}

// lockFixedPort holds an exclusive lock, shared by every conformance process on
// this machine, for the rest of the test, so tests of a fixed port in
// concurrently running combos take turns.
func lockFixedPort(t *testing.T, port string) {
	t.Helper()
	f, err := os.OpenFile(filepath.Join(os.TempDir(), "chisel-conformance-port-"+port+".lock"), os.O_CREATE|os.O_RDWR, 0o644)
	if err != nil {
		t.Fatal(err)
	}
	if err := syscall.Flock(int(f.Fd()), syscall.LOCK_EX); err != nil {
		f.Close()
		t.Fatal(err)
	}
	t.Cleanup(func() { f.Close() }) // closing releases the lock
}
