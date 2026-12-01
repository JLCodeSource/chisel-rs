package conformance_test

import (
	"fmt"
	"net"
	"regexp"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// SIGTERM and SIGINT cancel the interrupt context (share/cos/cos.go
// InterruptContext); the server drains and main returns nil, so the exit
// status is 0.
//
// conformance:tags mvp
func TestServerSIGTERMExitsZero(t *testing.T) {
	srv := harness.StartServer(t)
	srv.Signal(t, syscall.SIGTERM)
	if code := srv.WaitExit(t, 10*time.Second); code != 0 {
		t.Fatalf("server exit code %d after SIGTERM, want 0:\n%s", code, srv.Logs())
	}
}

// conformance:tags mvp
func TestServerSIGINTExitsZero(t *testing.T) {
	srv := harness.StartServer(t)
	srv.Signal(t, syscall.SIGINT)
	if code := srv.WaitExit(t, 10*time.Second); code != 0 {
		t.Fatalf("server exit code %d after SIGINT, want 0:\n%s", code, srv.Logs())
	}
}

// The client logs "Cancelled" (client/client_connect.go connectionLoop) and
// exits 0 when interrupted while connected.
//
// conformance:tags mvp
func TestClientSIGTERMExitsZero(t *testing.T) {
	srv := harness.StartServer(t)
	client := harness.StartClient(t, srv, echoRemote(t))
	client.Signal(t, syscall.SIGTERM)
	if code := client.WaitExit(t, 10*time.Second); code != 0 {
		t.Fatalf("client exit code %d after SIGTERM, want 0:\n%s", code, client.Logs())
	}
	client.WaitLog(t, "Cancelled", time.Second)
}

// conformance:tags mvp
func TestClientSIGINTExitsZero(t *testing.T) {
	srv := harness.StartServer(t)
	client := harness.StartClient(t, srv, echoRemote(t))
	client.Signal(t, syscall.SIGINT)
	if code := client.WaitExit(t, 10*time.Second); code != 0 {
		t.Fatalf("client exit code %d after SIGINT, want 0:\n%s", code, client.Logs())
	}
}

// Shutting the server down tears down its client tunnels: a connection held
// open through the tunnel is closed, and the client logs "Disconnected".
//
// conformance:tags mvp
func TestServerSIGTERMClosesClientTunnels(t *testing.T) {
	srv := harness.StartServer(t)
	echo := harness.StartEcho(t)
	local := fmt.Sprintf("127.0.0.1:%d", harness.FreePort(t))
	client := harness.StartClient(t, srv.Via("--max-retry-count", "0"), local+":"+echo)
	harness.WaitPort(t, local, 5*time.Second)
	harness.AssertRoundTrip(t, local)
	conn, err := net.Dial("tcp", local)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	srv.Signal(t, syscall.SIGTERM)
	conn.SetReadDeadline(time.Now().Add(8 * time.Second))
	buf := make([]byte, 1)
	if _, err := conn.Read(buf); err == nil || isTimeout(err) {
		t.Fatalf("tunnelled connection not closed by server shutdown: %v", err)
	}
	client.WaitLog(t, "Disconnected", 5*time.Second)
	if code := srv.WaitExit(t, 10*time.Second); code != 0 {
		t.Fatalf("server exit code %d after SIGTERM, want 0:\n%s", code, srv.Logs())
	}
}

// echoRemote starts an echo server and returns a remote forwarding a free local
// port to it.
func echoRemote(t testing.TB) string {
	t.Helper()
	return fmt.Sprintf("127.0.0.1:%d:%s", harness.FreePort(t), harness.StartEcho(t))
}

func isTimeout(err error) bool {
	ne, ok := err.(net.Error)
	return ok && ne.Timeout()
}

// -v turns on debug lines (server/server_handler.go: "Handshaking with",
// "Verifying configuration"); without it they are absent.
//
// conformance:tags mvp
func TestServerVerboseLogsDebugLines(t *testing.T) {
	srv := harness.StartServer(t, "-v")
	harness.StartClient(t, srv, echoRemote(t))
	srv.WaitLog(t, "Handshaking with", 5*time.Second)
	srv.WaitLog(t, "Verifying configuration", 5*time.Second)
}

// conformance:tags mvp
func TestServerQuietOmitsDebugLines(t *testing.T) {
	srv := harness.StartServer(t)
	harness.StartClient(t, srv, echoRemote(t))
	srv.WaitLog(t, "session#1: Open", 5*time.Second)
	if logs := srv.Logs(); strings.Contains(logs, "Handshaking") || strings.Contains(logs, "Verifying configuration") {
		t.Fatalf("debug lines without -v:\n%s", logs)
	}
}

// client/client_connect.go: c.Debugf("Handshaking...") and ("Sending config").
//
// conformance:tags mvp
func TestClientVerboseLogsDebugLines(t *testing.T) {
	srv := harness.StartServer(t)
	client := harness.StartClient(t, srv.Via("-v"), echoRemote(t))
	client.WaitLog(t, "Handshaking...", time.Second)
	client.WaitLog(t, "Sending config", time.Second)
}

// conformance:tags mvp
func TestClientQuietOmitsDebugLines(t *testing.T) {
	srv := harness.StartServer(t)
	client := harness.StartClient(t, srv, echoRemote(t))
	if logs := client.Logs(); strings.Contains(logs, "Handshaking...") || strings.Contains(logs, "Sending config") {
		t.Fatalf("debug lines without -v:\n%s", logs)
	}
}

var goTimestampRe = regexp.MustCompile(`^\d{4}/\d{2}/\d{2} \d{2}:\d{2}:\d{2} \S`)

func assertTimestamped(t *testing.T, name, logs string) {
	t.Helper()
	for _, line := range strings.Split(strings.TrimSpace(logs), "\n") {
		if !goTimestampRe.MatchString(line) {
			t.Errorf("%s line without Go's log timestamp: %q", name, line)
		}
	}
}

// server/server_handler.go:197: a session logs "Close (user=- addr=... duration=...)"
// when its client goes away.
//
// conformance:tags parity
func TestServerLogsSessionClose(t *testing.T) {
	srv := harness.StartServer(t)
	client := harness.StartClient(t, srv, echoRemote(t))
	srv.WaitLog(t, "session#1: Open", 5*time.Second)
	client.Signal(t, syscall.SIGTERM)
	client.WaitExit(t, 10*time.Second)
	srv.WaitLog(t, "session#1: Close (user=- addr=", 10*time.Second)
	if !regexp.MustCompile(`session#1: Close \(user=- addr=\S+ duration=[0-9.]+(ns|µs|ms|s|m|h)`).MatchString(srv.Logs()) {
		t.Fatalf("Close line lacks duration:\n%s", srv.Logs())
	}
}

// Go's log.Printf format: "2006/01/02 15:04:05 <prefix>: <msg>" (share/cio
// logger.go uses log.Ldate|log.Ltime).
//
// conformance:tags mvp
func TestLogLinesCarryGoTimestamp(t *testing.T) {
	srv := harness.StartServer(t)
	client := harness.StartClient(t, srv, echoRemote(t))
	srv.WaitLog(t, "session#1: Open", 5*time.Second)
	assertTimestamped(t, "server", srv.Logs())
	assertTimestamped(t, "client", client.Logs())
}
