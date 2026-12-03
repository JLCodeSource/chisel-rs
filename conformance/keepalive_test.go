package conformance_test

import (
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// Ports of test/e2e/keepalive_test.go and the ping behaviour of
// share/tunnel/tunnel.go keepAliveLoop (B-028, B-044, B-138).

// When the path goes silent (no FIN/RST) the client's keepalive ping times out,
// the connection is closed and the client reconnects, restoring the tunnel.
// Original: TestKeepAliveReconnect.
//
// conformance:tags viable
func TestKeepAliveReconnectsAfterDeadLink(t *testing.T) {
	srv := harness.StartServer(t)
	app := harness.StartAppendServer(t)
	proxy := harness.StartFreezableProxy(t, srv.Addr())
	via := srv.Via("--keepalive", "200ms", "--max-retry-interval", "1s")
	via.Port = proxy.Port
	local := harness.FreePort(t)
	client := harness.StartClient(t, via, fmt.Sprintf("127.0.0.1:%d:%s", local, app.Addr))
	url := fmt.Sprintf("http://127.0.0.1:%d", local)
	waitPostEquals(t, url, "hello", "hello!", 5*time.Second)

	proxy.FreezeExisting()

	waitPostEquals(t, url, "world", "world!", 15*time.Second)
	if n := strings.Count(client.Logs(), "Connected"); n < 2 {
		t.Fatalf("tunnel recovered without a reconnect (Connected x%d):\n%s", n, client.Logs())
	}
}

// The server pings an authenticated session at --keepalive intervals.
//
// conformance:tags viable
func TestServerSendsKeepalivePings(t *testing.T) {
	srv := harness.StartServer(t, "--keepalive", "200ms")
	c := harness.DialSSHPeer(t, srv.Port, "", "", true)
	c.SendConfig(t, idleRemote(t))
	waitFor(t, 5*time.Second, "3 pings from the server", func() bool { return c.Pings() >= 3 })
}

// --keepalive 0s disables server pings.
//
// conformance:tags viable
func TestServerKeepaliveZeroSendsNoPings(t *testing.T) {
	srv := harness.StartServer(t, "--keepalive", "0s")
	c := harness.DialSSHPeer(t, srv.Port, "", "", true)
	c.SendConfig(t, idleRemote(t))
	time.Sleep(1500 * time.Millisecond) // absence of a timer-driven event: wait several 200ms-equivalents
	if n := c.Pings(); n != 0 {
		t.Fatalf("server sent %d pings with --keepalive 0s", n)
	}
}

// A peer that never answers pings is dropped once CHISEL_PING_TIMEOUT expires.
//
// conformance:tags viable
func TestServerClosesSessionOnPingTimeout(t *testing.T) {
	srv := harness.StartServerEnv(t, []string{"CHISEL_PING_TIMEOUT=300ms"}, "--keepalive", "200ms")
	c := harness.DialSSHPeer(t, srv.Port, "", "", false)
	c.SendConfig(t, idleRemote(t))
	done := make(chan struct{})
	go func() { c.Wait(); close(done) }()
	select {
	case <-done:
	case <-time.After(10 * time.Second):
		t.Fatalf("server kept a session that never answers pings:\n%s", srv.Logs())
	}
	if c.Pings() == 0 {
		t.Fatal("session closed without any ping being sent")
	}
}

// The client pings at --keepalive intervals (observed with a fake server peer).
//
// conformance:tags viable
func TestClientSendsKeepalivePings(t *testing.T) {
	fake := harness.StartFakeServer(t)
	harness.StartClient(t, fake.Server().Via("--keepalive", "200ms"), idleRemote(t))
	waitFor(t, 5*time.Second, "3 pings from the client", func() bool { return fake.Pings() >= 3 })
}

// The client answers the server's keepalive "ping" with success and "pong",
// as Go's tunnel does on both sides (share/tunnel/tunnel_out_ssh.go:18-27).
// Go's keepAlivePing accepts an empty reply, so this is only visible on the
// wire; a fake server peer pings the client and checks the answer.
//
// conformance:tags parity
func TestClientAnswersServerPingWithPong(t *testing.T) {
	fake := harness.StartFakeServer(t)
	harness.StartClient(t, fake.Server().Via("--keepalive", "0s"), idleRemote(t))
	ok, payload := fake.PingClient(t)
	if !ok || string(payload) != "pong" {
		t.Fatalf("ping answered with ok=%v payload=%q, want ok=true payload=\"pong\"", ok, payload)
	}
}

// --keepalive 0s disables client pings.
//
// conformance:tags viable
func TestClientKeepaliveZeroSendsNoPings(t *testing.T) {
	fake := harness.StartFakeServer(t)
	harness.StartClient(t, fake.Server().Via("--keepalive", "0s"), idleRemote(t))
	time.Sleep(1500 * time.Millisecond) // absence of a timer-driven event
	if n := fake.Pings(); n != 0 {
		t.Fatalf("client sent %d pings with --keepalive 0s", n)
	}
}
