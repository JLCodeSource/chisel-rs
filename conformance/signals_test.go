package conformance_test

import (
	"net"
	"regexp"
	"runtime"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// Signal behaviours beyond the first SIGTERM/SIGINT (shutdown_test.go):
// B-130 (second signal forces exit), B-133 (SIGUSR2 stats) and B-134 (client
// SIGHUP cuts the reconnect backoff short). POSIX only.

func skipOnWindows(t *testing.T) {
	t.Helper()
	if runtime.GOOS == "windows" {
		t.Skip("POSIX signals (SIGHUP, SIGUSR2, forced second interrupt) are not delivered on windows")
	}
}

// A second SIGTERM while the first is still draining logs
// "second interrupt signal, forcing exit" and exits 1
// (share/cos/signal.go:23-30, InterruptContext). The drain is held open by an
// in-flight HTTP request and a long $CHISEL_SHUTDOWN_GRACE
// (share/cnet/http_server.go:63-69), so the first signal alone cannot finish it.
//
// conformance:tags parity
func TestServerSecondSignalForcesExit(t *testing.T) {
	skipOnWindows(t)
	srv := harness.StartServerEnv(t, []string{"CHISEL_SHUTDOWN_GRACE=60s"})
	// A request that never completes: the server counts it as active.
	conn, err := net.Dial("tcp", srv.Addr())
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if _, err := conn.Write([]byte("POST /health HTTP/1.1\r\nHost: x\r\nContent-Length: 10\r\n\r\nab")); err != nil {
		t.Fatal(err)
	}
	time.Sleep(500 * time.Millisecond) // let the server read the request
	srv.Signal(t, syscall.SIGTERM)
	time.Sleep(time.Second)
	if srv.Exited() {
		t.Fatalf("server exited after a single SIGTERM despite an in-flight request:\n%s", srv.Logs())
	}
	srv.Signal(t, syscall.SIGTERM)
	srv.WaitLog(t, "second interrupt signal, forcing exit", 5*time.Second)
	if code := srv.WaitExit(t, 5*time.Second); code != 1 {
		t.Fatalf("server exit code %d after a second SIGTERM, want 1:\n%s", code, srv.Logs())
	}
}

// goStatsSignal is the signal share/cos/signal.go:22 registers for the
// "SIGUSR2" stats line. Go hard-codes 0x1f (SIGUSR2 on darwin/bsd, SIGSYS on
// linux), so that number is what the Go binary reacts to on every platform.
const goStatsSignal = syscall.Signal(0x1f)

var statsLineRe = regexp.MustCompile(`received SIGUSR2, go-routines: \d+, go-memory-usage: \S+`)

// The stats line is logged for the server and for the client, and the process
// keeps running afterwards (share/cos/signal.go:24-30).
//
// conformance:tags parity
func TestServerStatsSignalLogsStats(t *testing.T) {
	skipOnWindows(t)
	srv := harness.StartServer(t)
	time.Sleep(1500 * time.Millisecond) // the handler registers ~1s after start
	srv.Signal(t, goStatsSignal)
	srv.WaitLog(t, "received SIGUSR2, go-routines:", 5*time.Second)
	if !statsLineRe.MatchString(srv.Logs()) {
		t.Fatalf("stats line malformed:\n%s", srv.Logs())
	}
	if srv.Exited() {
		t.Fatalf("server exited on the stats signal:\n%s", srv.Logs())
	}
	// repeatable
	srv.Signal(t, goStatsSignal)
	srv.WaitLogCount(t, "received SIGUSR2, go-routines:", 2, 5*time.Second)
}

// conformance:tags parity
func TestClientStatsSignalLogsStats(t *testing.T) {
	skipOnWindows(t)
	srv := harness.StartServer(t)
	client := harness.StartClient(t, srv, echoRemote(t))
	time.Sleep(1500 * time.Millisecond)
	client.Signal(t, goStatsSignal)
	client.WaitLog(t, "received SIGUSR2, go-routines:", 5*time.Second)
	if !statsLineRe.MatchString(client.Logs()) {
		t.Fatalf("stats line malformed:\n%s", client.Logs())
	}
	if client.Exited() {
		t.Fatalf("client exited on the stats signal:\n%s", client.Logs())
	}
}

// SIGHUP while the client waits out a reconnect backoff ends the wait at once
// (share/cos/signal.go AfterSignal, client/client_connect.go:68): with a 60s
// backoff and the server back up, the client reconnects within seconds.
//
// conformance:tags parity
func TestClientSIGHUPCutsBackoffShort(t *testing.T) {
	skipOnWindows(t)
	srv := harness.StartServer(t, "--key", "sighup-backoff")
	client := harness.StartClient(t, srv.Via("--min-retry-interval", "60s", "--max-retry-interval", "60s"), echoRemote(t))
	srv.Stop()
	client.WaitLog(t, "Retrying in 1m0s...", 10*time.Second)
	srv.Restart(t)
	// Without SIGHUP the client would sleep for a minute: it must still be
	// waiting a moment after the server is back.
	time.Sleep(time.Second)
	if n := strings.Count(client.Logs(), "Connected"); n != 1 {
		t.Fatalf("client reconnected before SIGHUP (%d Connected lines):\n%s", n, client.Logs())
	}
	client.Signal(t, syscall.SIGHUP)
	client.WaitLogCount(t, "Connected", 2, 8*time.Second)
	if client.Exited() {
		t.Fatalf("client exited on SIGHUP:\n%s", client.Logs())
	}
}
