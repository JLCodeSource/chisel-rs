package conformance_test

import (
	"fmt"
	"net"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// aclEchoServer starts a --reverse server whose only user may access nothing,
// so every remote is refused with `access to '<addr>' denied`: the refusal
// text is the server-side address the remote was decoded to.
func aclEchoServer(t *testing.T) *harness.Server {
	t.Helper()
	af := harness.WriteAuthFile(t, "nobody", "x", "^never$")
	return harness.StartServer(t, "--reverse", "--authfile", af)
}

func decodedAddr(t *testing.T, srv *harness.Server, remote string) string {
	t.Helper()
	return harness.DeniedAddr(t, srv, "nobody", "x", remote)
}

// B-090 B-091 B-092
// conformance:tags viable
func TestRemoteFormsDecodeToServerAddress(t *testing.T) {
	srv := aclEchoServer(t)
	local, remote := harness.FreePort(t), harness.FreePort(t)
	cases := []struct{ remote, want string }{
		{fmt.Sprint(remote), fmt.Sprintf("127.0.0.1:%d", remote)},
		{fmt.Sprintf("example.com:%d", remote), fmt.Sprintf("example.com:%d", remote)},
		{fmt.Sprintf("%d:example.com:%d", local, remote), fmt.Sprintf("example.com:%d", remote)},
		{fmt.Sprintf("127.0.0.1:%d:example.com:%d", local, remote), fmt.Sprintf("example.com:%d", remote)},
		{fmt.Sprintf("[::1]:%d", remote), fmt.Sprintf("[::1]:%d", remote)},
		{fmt.Sprintf("%d:[::1]:%d", local, remote), fmt.Sprintf("[::1]:%d", remote)},
		{fmt.Sprintf("%d/TCP", remote), fmt.Sprintf("127.0.0.1:%d", remote)},
		{fmt.Sprintf("%d/tcp", remote), fmt.Sprintf("127.0.0.1:%d", remote)},
		{fmt.Sprintf("R:%d", remote), fmt.Sprintf("R:0.0.0.0:%d", remote)},
		{fmt.Sprintf("R:%d:example.com:%d", local, remote), fmt.Sprintf("R:0.0.0.0:%d", local)},
		{fmt.Sprintf("R:127.0.0.1:%d:example.com:%d", local, remote), fmt.Sprintf("R:127.0.0.1:%d", local)},
	}
	for _, c := range cases {
		t.Run(c.remote, func(t *testing.T) {
			if got := decodedAddr(t, srv, c.remote); got != c.want {
				t.Fatalf("remote %q decoded to %q, want %q", c.remote, got, c.want)
			}
		})
	}
}

// B-090 B-093
// conformance:tags viable
func TestRemoteInvalidFormsAreRejected(t *testing.T) {
	srv := harness.StartServer(t)
	for _, remote := range []string{"0", "65536", "host:", "x:y", "localhost:99999", "localhost:0", "18981:localhost:abc", "a:b:c:d:e", "1:2:3:4:5", ""} {
		t.Run(remote, func(t *testing.T) {
			r, out := failingClient(t, srv.Addr(), remote)
			if r.Code != 1 {
				t.Fatalf("exit %d, want 1:\n%s", r.Code, out)
			}
			assertContains(t, "client logs", out, fmt.Sprintf("Failed to decode remote '%s': ", remote))
		})
	}
}

// B-090 B-093 (Go's reason strings)
// conformance:tags parity
func TestRemoteInvalidFormReasons(t *testing.T) {
	srv := harness.StartServer(t)
	cases := map[string]string{
		"0":                   "Missing ports",
		"65536":               "Missing ports",
		"host:":               "Missing ports",
		"localhost:99999":     "Missing ports",
		"localhost:0":         "Missing ports",
		"18981:localhost:abc": "Missing ports",
		"a:b:c:d:e":           "Invalid remote",
		"1:2:3:4:5":           "Invalid remote",
		"":                    "Invalid remote",
	}
	for remote, reason := range cases {
		t.Run(remote, func(t *testing.T) {
			_, out := failingClient(t, srv.Addr(), remote)
			assertContains(t, "client logs", out, fmt.Sprintf("Failed to decode remote '%s': %s", remote, reason))
		})
	}
}

// B-091
// conformance:tags parity
func TestRemoteCrossProtocolIsRejected(t *testing.T) {
	srv := harness.StartServer(t)
	r, out := failingClient(t, srv.Addr(), "18981/tcp:127.0.0.1:8000/udp")
	if r.Code != 1 {
		t.Fatalf("exit %d, want 1:\n%s", r.Code, out)
	}
	assertContains(t, "client logs", out, "cross-protocol remotes are not supported yet")
}

// B-091 (suffix is case-insensitive)
// conformance:tags viable
func TestRemoteProtocolSuffixIsCaseInsensitive(t *testing.T) {
	srv := harness.StartServer(t)
	echo := harness.StartEcho(t)
	local := harness.FreePort(t)
	harness.StartClient(t, srv, fmt.Sprintf("127.0.0.1:%d:%s/TCP", local, echo))
	addr := fmt.Sprintf("127.0.0.1:%d", local)
	harness.WaitPort(t, addr, 5*time.Second)
	harness.AssertRoundTrip(t, addr)
}

// B-090 (omitted local host listens on every interface)
// conformance:tags viable
func TestRemoteLocalHostDefaultsToAllInterfaces(t *testing.T) {
	srv := harness.StartServer(t)
	echo := harness.StartEcho(t)
	open, loop := harness.FreePort(t), harness.FreePort(t)
	harness.StartClient(t, srv, fmt.Sprintf("%d:%s", open, echo), fmt.Sprintf("127.0.0.1:%d:%s", loop, echo))
	harness.WaitPort(t, fmt.Sprintf("127.0.0.1:%d", open), 5*time.Second)
	harness.AssertRoundTrip(t, fmt.Sprintf("127.0.0.2:%d", open)) // reachable on another loopback address
	harness.WaitPort(t, fmt.Sprintf("127.0.0.1:%d", loop), 5*time.Second)
	if c, err := net.DialTimeout("tcp", fmt.Sprintf("127.0.0.2:%d", loop), time.Second); err == nil {
		c.Close()
		t.Fatalf("explicit 127.0.0.1 local host must not listen on 127.0.0.2")
	}
}

// B-052 (every local listener is checked before connecting)
// conformance:tags parity
func TestClientCannotListenIsFatalBeforeConnecting(t *testing.T) {
	srv := harness.StartServer(t)
	local := harness.FreePort(t)
	remote := fmt.Sprintf("203.0.113.1:%d:127.0.0.1:%d", local, harness.FreePort(t))
	r, out := failingClient(t, srv.Addr(), remote)
	if r.Code != 1 {
		t.Fatalf("exit %d, want 1:\n%s", r.Code, out)
	}
	assertContains(t, "client logs", out, fmt.Sprintf("Client cannot listen on 203.0.113.1:%d", local))
	if strings.Contains(out, "Connected") {
		t.Fatalf("client connected despite unbindable listener:\n%s", out)
	}
}
