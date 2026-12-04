package conformance_test

import (
	"fmt"
	"net/http"
	"sync"
	"syscall"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// B-159
// conformance:tags viable
func TestConfigTimeoutClosesConnectionWithoutConfig(t *testing.T) {
	configlessConnectionLifetime(t, []string{"CHISEL_CONFIG_TIMEOUT=1s"}, 6*time.Second)
}

// configlessConnectionLifetime starts a server (with env), opens an SSH
// connection that never sends its config request, and returns how long the
// server kept it open, failing if that exceeds limit.
func configlessConnectionLifetime(t *testing.T, env []string, limit time.Duration) time.Duration {
	t.Helper()
	srv := harness.StartServerEnv(t, env)
	c := harness.DialSSH(t, srv.Port, "", "")
	start := time.Now()
	done := make(chan time.Duration, 1)
	go func() { c.Wait(); done <- time.Since(start) }()
	select {
	case d := <-done:
		return d
	case <-time.After(limit):
		t.Fatalf("server kept a config-less connection open for %s (env %v):\n%s", limit, env, srv.Logs())
		return 0
	}
}

// B-164
// conformance:tags viable
func TestShutdownGraceBoundsInFlightRequests(t *testing.T) {
	release := make(chan struct{})
	var once sync.Once
	t.Cleanup(func() { once.Do(func() { close(release) }) })
	backend := harness.StartHTTP(t, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { <-release }))
	srv := harness.StartServerEnv(t, []string{"CHISEL_SHUTDOWN_GRACE=500ms"}, "--backend", "http://"+backend)
	go http.Get("http://" + srv.Addr() + "/hang")
	time.Sleep(300 * time.Millisecond) // let the request reach the backend
	start := time.Now()
	srv.Signal(t, syscall.SIGTERM)
	srv.WaitExit(t, 10*time.Second)
	if d := time.Since(start); d > 3*time.Second {
		t.Fatalf("shutdown took %s with CHISEL_SHUTDOWN_GRACE=500ms (default grace is 5s)", d)
	}
}

// B-157
// conformance:tags viable
func TestWSTimeoutAbortsStalledHandshake(t *testing.T) {
	silent := harness.StartSilentListener(t)
	start := time.Now()
	r := harness.Run(t, harness.Cmd{
		Bin:  harness.ClientBin(t),
		Args: []string{"client", "--max-retry-count", "0", fmt.Sprintf("127.0.0.1:%d", silent), idleRemote(t)},
		Env:  []string{"CHISEL_WS_TIMEOUT=1s"},
	}, 20*time.Second)
	if r.Code == 0 || time.Since(start) > 8*time.Second {
		t.Fatalf("want failure within a few seconds of CHISEL_WS_TIMEOUT=1s, got exit %d after %s:\n%s%s", r.Code, time.Since(start), r.Stdout, r.Stderr)
	}
}

// B-158: Go reads CHISEL_SSH_TIMEOUT into ssh.ClientConfig.Timeout but
// connects with ssh.NewClientConn, which ignores it (client/client.go:193). So a
// server that upgrades the WebSocket and then stalls keeps the client waiting
// whatever the variable says. An upstream bug (docs/upstream-notes.md); the port
// matches Go and does not read the variable.
// conformance:tags viable
func TestSSHTimeoutDoesNotAbortStalledSSHHandshake(t *testing.T) {
	port, upgrades := harness.StartStalledWSServer(t)
	p := harness.Spawn(t, harness.Cmd{
		Bin:  harness.ClientBin(t),
		Args: []string{"client", "--max-retry-count", "0", fmt.Sprintf("127.0.0.1:%d", port), idleRemote(t)},
		Env:  []string{"CHISEL_SSH_TIMEOUT=1s"},
	})
	// Honoured, a 1s timeout would end the only attempt (and so the client) well before this.
	time.Sleep(4 * time.Second)
	if p.Exited() || upgrades() != 1 {
		t.Fatalf("want the client still waiting on its one stalled SSH handshake 4s after CHISEL_SSH_TIMEOUT=1s; exited=%v, upgrades=%d", p.Exited(), upgrades())
	}
}

// B-156
// conformance:tags viable
func TestWSBufferSizeEnvironmentKeepsTunnelsWorking(t *testing.T) {
	env := []string{"CHISEL_WS_BUFF_SIZE=4096"}
	harness.AssertTunnelEnv(t, harness.StartServerEnv(t, env), env)
}
