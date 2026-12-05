package conformance_test

import (
	"errors"
	"fmt"
	"net"
	"regexp"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
	"golang.org/x/crypto/ssh"
)

// Reverse-tunnel (R:) end-to-end tests that complement base_test.go
// (TestReverse, TestMultipleRemotesMixedDirections, listener release),
// socks_test.go (TestSocksReverse) and server_flags_test.go
// (TestReverseRejectedWithoutFlag). Ported from upstream test/e2e/reverse
// style cases in black-box form, plus the bind-failure and dial-failure
// edge cases (server/server_handler.go:141-145, share/tunnel/tunnel_out_ssh.go:71-75).

// holdPort occupies a TCP port on all interfaces for the test's lifetime.
func holdPort(t *testing.T) int {
	t.Helper()
	l, err := net.Listen("tcp", ":0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { l.Close() })
	return l.Addr().(*net.TCPAddr).Port
}

// spawnRejected runs a client that must fail (no retries) and returns it
// once it has exited non-zero.
func spawnRejected(t *testing.T, srv *harness.Server, remotes ...string) *harness.Proc {
	t.Helper()
	c := harness.SpawnClient(t, srv.Via("--max-retry-count", "0"), remotes...)
	if code := c.WaitExit(t, 10*time.Second); code == 0 {
		t.Fatalf("client exit 0, want failure:\n%s", c.Logs())
	}
	return c
}

// B-103: the server cannot bind the reverse remote, so it rejects the
// config and the session ends (client exits with --max-retry-count 0).
//
// conformance:tags viable
func TestReverseBindFailureRejectsSession(t *testing.T) {
	busy := holdPort(t)
	srv := harness.StartServer(t, "--reverse")
	echo := harness.StartEcho(t)
	c := spawnRejected(t, srv, fmt.Sprintf("R:%d:%s", busy, echo))
	assertContains(t, "client logs", c.Logs(), "Server cannot listen on")
	if strings.Contains(c.Logs(), "Connected") {
		t.Fatalf("session must not be established:\n%s", c.Logs())
	}
}

// A failed bind must not poison the server: another client can still use
// a free reverse port afterwards.
//
// conformance:tags viable
func TestReverseBindFailureLeavesServerUsable(t *testing.T) {
	busy := holdPort(t)
	srv := harness.StartServer(t, "--reverse")
	echo := harness.StartEcho(t)
	spawnRejected(t, srv, fmt.Sprintf("R:%d:%s", busy, echo))

	free := harness.FreePort(t)
	harness.StartClient(t, srv, fmt.Sprintf("R:127.0.0.1:%d:%s", free, echo))
	a := fmt.Sprintf("127.0.0.1:%d", free)
	harness.WaitPort(t, a, harness.PortWait)
	harness.AssertRoundTrip(t, a)
}

// One unbindable remote among several fails the whole config.
//
// conformance:tags viable
func TestReverseBindFailureOneOfManyRejectsAll(t *testing.T) {
	busy := holdPort(t)
	srv := harness.StartServer(t, "--reverse")
	echo := harness.StartEcho(t)
	good := harness.FreePort(t)
	c := spawnRejected(t, srv, fmt.Sprintf("R:127.0.0.1:%d:%s", good, echo), fmt.Sprintf("R:%d:%s", busy, echo))
	assertContains(t, "client logs", c.Logs(), "Server cannot listen on")
	if err := harness.TryWaitPort(fmt.Sprintf("127.0.0.1:%d", good), time.Second); err == nil {
		t.Fatal("good remote must not be listening after the config was rejected")
	}
}

// Several R: remotes in one client each get their own listener.
//
// conformance:tags viable
func TestReverseMultipleRemotes(t *testing.T) {
	srv := harness.StartServer(t, "--reverse")
	var remotes, addrs []string
	for i := 0; i < 3; i++ {
		echo := harness.StartEcho(t)
		p := harness.FreePort(t)
		remotes = append(remotes, fmt.Sprintf("R:127.0.0.1:%d:%s", p, echo))
		addrs = append(addrs, fmt.Sprintf("127.0.0.1:%d", p))
	}
	harness.StartClient(t, srv, remotes...)
	for _, a := range addrs {
		harness.WaitPort(t, a, harness.PortWait)
		harness.AssertRoundTrip(t, a)
	}
}

// The R: local host decides where the server binds: an explicit 127.0.0.1
// is not reachable via another loopback address, the default (0.0.0.0) is.
//
// conformance:tags viable
func TestReverseLocalHostOverride(t *testing.T) {
	harness.RequireSecondLoopback(t)
	srv := harness.StartServer(t, "--reverse")
	echo := harness.StartEcho(t)
	pinned, open := harness.FreePort(t), harness.FreePort(t)
	harness.StartClient(t, srv,
		fmt.Sprintf("R:127.0.0.1:%d:%s", pinned, echo),
		fmt.Sprintf("R:%d:%s", open, echo))
	harness.WaitPort(t, fmt.Sprintf("127.0.0.1:%d", pinned), harness.PortWait)
	harness.WaitPort(t, fmt.Sprintf("127.0.0.1:%d", open), harness.PortWait)
	harness.AssertRoundTrip(t, fmt.Sprintf("127.0.0.2:%d", open))
	if c, err := net.DialTimeout("tcp", fmt.Sprintf("127.0.0.2:%d", pinned), time.Second); err == nil {
		c.Close()
		t.Fatal("127.0.0.1-bound reverse listener reachable on 127.0.0.2")
	}
}

// crs-078: when the client cannot dial the reverse target, the failure is
// logged (debug) and the tunnel connection closes without data.
//
// conformance:tags viable
func TestReverseClientDialFailureLogged(t *testing.T) {
	srv := harness.StartServer(t, "--reverse")
	dead := harness.FreePort(t)
	rev := harness.FreePort(t)
	c := harness.StartClient(t, srv.Via("-v"), fmt.Sprintf("R:127.0.0.1:%d:127.0.0.1:%d", rev, dead))
	a := fmt.Sprintf("127.0.0.1:%d", rev)
	harness.WaitPort(t, a, harness.PortWait)
	conn, err := net.Dial("tcp", a)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	conn.SetReadDeadline(time.Now().Add(10 * time.Second))
	buf := make([]byte, 1)
	if n, err := conn.Read(buf); n != 0 || err == nil {
		t.Fatalf("read %d bytes, err %v; want closed connection", n, err)
	}
	c.WaitLog(t, "Failed to dial", 10*time.Second)
	if c.Exited() {
		t.Fatalf("client must survive a failed dial:\n%s", c.Logs())
	}
}

// B-185: a client with no reverse remotes runs its tunnel with Outbound off,
// so it refuses every channel the server opens to it
// (share/tunnel/tunnel_out_ssh.go:35-40): the open fails with reason
// Prohibited and message "Denied outbound connection", and the client logs
// "client: tun: Denied outbound connection" at debug. A fake server peer
// opens the channel, as a real server only does for an R: remote.
//
// conformance:tags parity
func TestClientWithoutReverseRemotesDeniesServerChannels(t *testing.T) {
	fake := harness.StartFakeServer(t)
	client := harness.StartClient(t, fake.Server().Via("-v", "--keepalive", "0s"), idleRemote(t))
	waitFor(t, 5*time.Second, "the client config", func() bool { return fake.Conns() >= 1 })
	err := fake.OpenChannel(t, harness.StartEcho(t))
	var openErr *ssh.OpenChannelError
	if !errors.As(err, &openErr) || openErr.Reason != ssh.Prohibited || openErr.Message != "Denied outbound connection" {
		t.Fatalf("channel open: %v, want prohibited \"Denied outbound connection\"", err)
	}
	line := regexp.MustCompile(`(?m)^\d{4}/\d\d/\d\d \d\d:\d\d:\d\d client: tun: Denied outbound connection$`)
	waitFor(t, 5*time.Second, "Denied outbound connection debug line", func() bool { return line.MatchString(client.Logs()) })
}

// B-185: a client with an R: remote but no socks remote has Outbound on and
// SOCKS off (client/client.go, Socks: hasReverse && hasSocks), so it refuses a
// socks or socks-UDP channel the server opens (share/tunnel/tunnel_out_ssh.go:
// 50-54): reason Prohibited, message "SOCKS5 is not enabled", and the debug
// line "client: tun: Denied socks request, please enable socks".
//
// conformance:tags parity
func TestClientWithoutSocksDeniesServerSocksChannels(t *testing.T) {
	fake := harness.StartFakeServer(t)
	remote := fmt.Sprintf("R:127.0.0.1:%d:%s", harness.FreePort(t), harness.StartEcho(t))
	client := harness.StartClient(t, fake.Server().Via("-v", "--keepalive", "0s"), remote)
	waitFor(t, 5*time.Second, "the client config", func() bool { return fake.Conns() >= 1 })
	line := regexp.MustCompile(`(?m)^\d{4}/\d\d/\d\d \d\d:\d\d:\d\d client: tun: Denied socks request, please enable socks$`)
	for _, dst := range []string{"socks", "socks-udp-v1"} {
		err := fake.OpenChannel(t, dst)
		var openErr *ssh.OpenChannelError
		if !errors.As(err, &openErr) || openErr.Reason != ssh.Prohibited || openErr.Message != "SOCKS5 is not enabled" {
			t.Fatalf("%s channel open: %v, want prohibited \"SOCKS5 is not enabled\"", dst, err)
		}
	}
	waitFor(t, 5*time.Second, "two Denied socks request debug lines", func() bool {
		return len(line.FindAllString(client.Logs(), -1)) == 2
	})
}
