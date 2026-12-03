package conformance_test

import (
	"fmt"
	"net"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// Behaviour of CHISEL_SSH_WAIT, CHISEL_PING_TIMEOUT (client side) and
// CHISEL_DIAL_TIMEOUT (B-137, B-138, B-160, B-161, B-162). The server-side
// ping timeout lives in keepalive_test.go.

// readUntilClosed reads from c until it fails and returns how long that took,
// failing the test if the peer keeps the connection open for limit.
func readUntilClosed(t *testing.T, c net.Conn, limit time.Duration) time.Duration {
	t.Helper()
	start := time.Now()
	c.SetReadDeadline(start.Add(limit))
	buf := make([]byte, 64)
	for {
		if _, err := c.Read(buf); err != nil {
			if ne, ok := err.(net.Error); ok && ne.Timeout() {
				t.Fatalf("connection still open after %s", limit)
			}
			return time.Since(start)
		}
	}
}

// dialUntilClosed connects to the local port and returns how long the peer
// took to close the connection.
func dialUntilClosed(t *testing.T, port int, limit time.Duration) time.Duration {
	t.Helper()
	c, err := net.Dial("tcp", fmt.Sprintf("127.0.0.1:%d", port))
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	return readUntilClosed(t, c, limit)
}

// unconnectedClientPort starts a client (with extra env) whose server never
// answers, so its tunnel never comes up, and returns its listening local port.
func unconnectedClientPort(t *testing.T, env []string) int {
	t.Helper()
	silent := harness.StartSilentListener(t)
	local := harness.FreePort(t)
	harness.Spawn(t, harness.Cmd{
		Bin:  harness.ClientBin(t),
		Args: []string{"client", fmt.Sprintf("127.0.0.1:%d", silent), fmt.Sprintf("127.0.0.1:%d:127.0.0.1:1", local)},
		Env:  env,
	})
	harness.WaitPort(t, fmt.Sprintf("127.0.0.1:%d", local), harness.PortWait)
	return local
}

// udpsocksClientPort starts a --socks5 server and a client (with extra env)
// with a udpsocks remote, and returns the remote's listening local port.
func udpsocksClientPort(t *testing.T, env []string) int {
	t.Helper()
	srv := harness.StartServer(t, "--socks5")
	local := harness.FreePort(t)
	harness.StartClientEnv(t, srv, env, fmt.Sprintf("127.0.0.1:%d:udpsocks", local))
	harness.WaitPort(t, fmt.Sprintf("127.0.0.1:%d", local), harness.PortWait)
	return local
}

// With no SSH connection yet, a local connection waits CHISEL_SSH_WAIT and is
// then dropped (share/tunnel/tunnel.go:127; default 35s).
//
// conformance:tags viable
func TestSSHWaitDropsLocalConnectionWhenNotConnected(t *testing.T) {
	local := unconnectedClientPort(t, []string{"CHISEL_SSH_WAIT=1s"})
	if d := dialUntilClosed(t, local, 10*time.Second); d < 700*time.Millisecond {
		t.Fatalf("connection dropped after %s, before CHISEL_SSH_WAIT=1s", d)
	}
}

// CHISEL_PING_TIMEOUT bounds the client's keepalive ping independently of
// --keepalive (share/tunnel/tunnel.go:191). With a 5s keepalive and a 300ms
// timeout a frozen link is noticed after ~5.3s; without the override ~10s.
//
// conformance:tags viable
func TestClientPingTimeoutDetectsDeadLinkSooner(t *testing.T) {
	srv := harness.StartServer(t)
	app := harness.StartAppendServer(t)
	proxy := harness.StartFreezableProxy(t, srv.Addr())
	via := srv.Via("--keepalive", "5s", "--max-retry-interval", "1s")
	via.Port = proxy.Port
	local := harness.FreePort(t)
	client := harness.StartClientEnv(t, via, []string{"CHISEL_PING_TIMEOUT=300ms"}, fmt.Sprintf("127.0.0.1:%d:%s", local, app.Addr))
	url := fmt.Sprintf("http://127.0.0.1:%d", local)
	waitPostEquals(t, url, "hello", "hello!", 5*time.Second)

	proxy.FreezeExisting()
	start := time.Now()
	waitPostEquals(t, url, "world", "world!", 9*time.Second)
	if d := time.Since(start); d > 9*time.Second {
		t.Fatalf("recovery took %s", d)
	}
	if n := strings.Count(client.Logs(), "Connected"); n < 2 {
		t.Fatalf("tunnel recovered without a reconnect (Connected x%d):\n%s", n, client.Logs())
	}
}

// A udpsocks client that never completes its handshake is cut off after
// CHISEL_DIAL_TIMEOUT (share/tunnel/socks_proxy.go:179; default 30s).
//
// conformance:tags viable
func TestDialTimeoutCutsOffStalledSocksHandshake(t *testing.T) {
	local := udpsocksClientPort(t, []string{"CHISEL_DIAL_TIMEOUT=1s"})
	if d := dialUntilClosed(t, local, 10*time.Second); d < 700*time.Millisecond {
		t.Fatalf("handshake cut off after %s, before CHISEL_DIAL_TIMEOUT=1s", d)
	}
}

// unreachableTarget is an address whose SYNs vanish (RFC 1918, normally unrouted), so a dial
// to it can only end by timing out. It skips the test where that does not hold: the address
// answers, or the network fails the dial at once instead.
func unreachableTarget(t *testing.T) string {
	t.Helper()
	const blackhole = "10.255.255.1:81"
	if c, err := net.DialTimeout("tcp", blackhole, 500*time.Millisecond); err == nil {
		c.Close()
		t.Skip("blackhole address answered")
	} else if ne, ok := err.(net.Error); !ok || !ne.Timeout() {
		t.Skipf("environment fails fast instead of timing out: %v", err)
	}
	return blackhole
}

// The server gives up dialling an unresponsive target after
// CHISEL_DIAL_TIMEOUT and rejects the channel with Go's net error text
// (share/tunnel/tunnel_out_ssh.go:70; default 30s).
//
// conformance:tags viable
func TestDialTimeoutRejectsUnreachableTarget(t *testing.T) {
	blackhole := unreachableTarget(t)
	srv := harness.StartServerEnv(t, []string{"CHISEL_DIAL_TIMEOUT=1s"})
	local := harness.FreePort(t)
	client := harness.StartClient(t, srv, fmt.Sprintf("127.0.0.1:%d:%s", local, blackhole))
	if d := dialUntilClosed(t, local, 10*time.Second); d < 700*time.Millisecond {
		t.Fatalf("connection closed after %s, before CHISEL_DIAL_TIMEOUT=1s", d)
	}
	client.WaitLog(t, "i/o timeout", 5*time.Second)
}

// The client is an exit side too: for a reverse remote it dials the target, with the
// same CHISEL_DIAL_TIMEOUT, and rejects the channel with Go's net error text, which the
// server (the inbound side here) reports (share/tunnel/tunnel_out_ssh.go:66-76).
//
// conformance:tags viable
func TestDialTimeoutRejectsUnreachableReverseTarget(t *testing.T) {
	blackhole := unreachableTarget(t)
	srv := harness.StartServer(t, "--reverse")
	local := harness.FreePort(t)
	harness.StartClientEnv(t, srv, []string{"CHISEL_DIAL_TIMEOUT=1s"}, fmt.Sprintf("R:127.0.0.1:%d:%s", local, blackhole))
	harness.WaitPort(t, fmt.Sprintf("127.0.0.1:%d", local), 5*time.Second)
	// Closed after the client's 1s dial timeout, not after the OS gives up on the SYN.
	if d := dialUntilClosed(t, local, 6*time.Second); d < 700*time.Millisecond {
		t.Fatalf("connection closed after %s, before CHISEL_DIAL_TIMEOUT=1s", d)
	}
	srv.WaitLog(t, "i/o timeout", 5*time.Second)
}
