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
	srv := harness.StartServerEnv(t, []string{"CHISEL_CONFIG_TIMEOUT=1s"})
	c := harness.DialSSH(t, srv.Port, "", "")
	done := make(chan struct{})
	go func() { c.Wait(); close(done) }()
	select {
	case <-done:
	case <-time.After(6 * time.Second):
		t.Fatalf("server kept a config-less connection open past CHISEL_CONFIG_TIMEOUT=1s:\n%s", srv.Logs())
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

// B-156
// conformance:tags viable
func TestWSBufferSizeEnvironmentKeepsTunnelsWorking(t *testing.T) {
	env := []string{"CHISEL_WS_BUFF_SIZE=4096"}
	srv := harness.StartServerEnv(t, env)
	echo := harness.StartEcho(t)
	local := harness.FreePort(t)
	harness.StartClientEnv(t, srv, env, fmt.Sprintf("127.0.0.1:%d:%s", local, echo))
	addr := fmt.Sprintf("127.0.0.1:%d", local)
	harness.WaitPort(t, addr, 5*time.Second)
	harness.AssertRoundTrip(t, addr)
}
