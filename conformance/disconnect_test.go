package conformance_test

import (
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// When the server goes away the client logs "Disconnected"; with
// --max-retry-count 0 it gives up at once and exits non-zero
// (client/client_connect.go connectionLoop: "Give up", "connection attempts
// exhausted").
//
// conformance:tags mvp
func TestClientExitsWhenServerDropsAndRetriesExhausted(t *testing.T) {
	srv := harness.StartServer(t)
	echo := harness.StartEcho(t)
	remote := fmt.Sprintf("127.0.0.1:%d:%s", harness.FreePort(t), echo)
	client := harness.StartClient(t, srv.Via("--max-retry-count", "0"), remote)
	srv.Stop()
	code := client.WaitExit(t, 5*time.Second)
	if code == 0 {
		t.Fatalf("client exited 0, want non-zero:\n%s", client.Logs())
	}
	client.WaitLog(t, "Disconnected", time.Second)
}

// With unlimited retries (the default) a client whose server goes away keeps
// retrying and reconnects when a server with the same key comes back on the
// same port, and its tunnel works again (client/client_connect.go
// connectionLoop: "Retrying in ...", then connectionOnce succeeds).
//
// conformance:tags mvp
func TestClientReconnectsAfterServerRestart(t *testing.T) {
	srv := harness.StartServer(t, "--key", "restart-key")
	echo := harness.StartEcho(t)
	local := harness.FreePort(t)
	remote := fmt.Sprintf("127.0.0.1:%d:%s", local, echo)
	client := harness.StartClient(t, srv.Via("--min-retry-interval", "100ms", "--max-retry-interval", "500ms"), remote)
	addr := fmt.Sprintf("127.0.0.1:%d", local)
	harness.WaitPort(t, addr, 5*time.Second)
	harness.AssertRoundTrip(t, addr)

	srv.Restart(t)

	client.WaitLog(t, "Retrying in", 5*time.Second)
	client.WaitLogCount(t, "Connected", 2, 15*time.Second)
	if client.Exited() {
		t.Fatalf("client exited after server restart:\n%s", client.Logs())
	}
	harness.WaitPort(t, addr, 5*time.Second)
	harness.AssertRoundTrip(t, addr)
}

// --max-retry-count N retries N times after the connection is lost, then
// gives up and exits non-zero ("Retrying in" is logged once per retry).
//
// conformance:tags mvp
func TestClientGivesUpAfterMaxRetryCount(t *testing.T) {
	srv := harness.StartServer(t)
	echo := harness.StartEcho(t)
	remote := fmt.Sprintf("127.0.0.1:%d:%s", harness.FreePort(t), echo)
	client := harness.StartClient(t, srv.Via("--max-retry-count", "2", "--min-retry-interval", "100ms", "--max-retry-interval", "200ms"), remote)
	srv.Stop()
	code := client.WaitExit(t, 15*time.Second)
	if code == 0 {
		t.Fatalf("client exited 0, want non-zero:\n%s", client.Logs())
	}
	client.WaitLog(t, "Give up", time.Second)
	if n := strings.Count(client.Logs(), "Retrying in"); n != 2 {
		t.Fatalf("logged \"Retrying in\" %d times, want 2:\n%s", n, client.Logs())
	}
}

// A connection reset (not a clean close) ends the session with a read error,
// which the client logs as "Connection error: <cause>"; a clean disconnect
// logs only "Disconnected" (client/client_connect.go connectionLoop).
//
// The reset must reach an idle client. After an RST, Linux reports
// ECONNRESET once, to whichever syscall comes first: if the client is
// writing at that moment, its write takes it and the read loop then sees a
// plain EOF ("unexpected EOF", like a clean close). Go's client does this
// whichever server it talks to (the Rust client still names the reset). So the
// test waits for "Connected" (handshake and config done,
// nothing left to send; keepalive is 25s) rather than probing the tunnel,
// since a probe makes the client open and close a channel just as the reset
// lands (crs-8ub).
//
// conformance:tags mvp
func TestClientLogsConnectionErrorOnReset(t *testing.T) {
	srv := harness.StartServer(t)
	echo := harness.StartEcho(t)
	proxy := harness.StartResetProxy(t, srv.Addr())
	via := srv.Via("--max-retry-count", "0").Through(proxy.Port)
	local := harness.FreePort(t)
	client := harness.StartClient(t, via, fmt.Sprintf("127.0.0.1:%d:%s", local, echo))
	client.WaitLog(t, "Connected", 5*time.Second)

	proxy.ResetExisting()

	client.WaitLog(t, "Connection error: ", 5*time.Second)
	// The idle client's read fails with the platform's reset text, which Go
	// gives (resetRead without its syscall: "connection reset by peer" on
	// POSIX, "An existing connection was forcibly closed ..." on Windows);
	// POSIX "broken pipe" (a failed write) is accepted too, as either names a
	// reset, not a clean EOF. Windows reports a write after a reset with the
	// same reset text.
	_, reset, _ := strings.Cut(resetRead(t), ": ")
	time.Sleep(200 * time.Millisecond)
	if logs := client.Logs(); !strings.Contains(logs, reset) && !strings.Contains(logs, "broken pipe") {
		t.Fatalf("Connection error does not name the reset (%q):\n%s", reset, logs)
	}
}
