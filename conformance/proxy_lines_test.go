package conformance_test

import (
	"fmt"
	"net"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// B-145: the info-level proxy line "tun: proxy#<remote>: Listening"
// (share/tunnel/tunnel_in_proxy.go:61) appears without -v, on the client for
// its own listeners.
//
// conformance:tags parity
func TestClientLogsProxyListening(t *testing.T) {
	srv := harness.StartServer(t)
	remote := echoRemote(t)
	client := harness.StartClient(t, srv, remote)
	local, target := splitRemote(remote)
	port := target[strings.LastIndex(target, ":")+1:]
	client.WaitLog(t, "client: tun: proxy#"+local+"=>"+port+": Listening", 5*time.Second)
}

// B-145: the server logs the same line for a reverse remote it binds, under
// the session prefix.
//
// conformance:tags parity
func TestServerLogsReverseProxyListening(t *testing.T) {
	srv := harness.StartServer(t, "--reverse")
	port := harness.FreePort(t)
	echo := harness.StartEcho(t)
	harness.StartClient(t, srv, fmt.Sprintf("R:127.0.0.1:%d:%s", port, echo))
	srv.WaitLog(t, fmt.Sprintf("session#1: tun: proxy#R:127.0.0.1:%d=>", port), 5*time.Second)
	srv.WaitLog(t, ": Listening", 5*time.Second)
}

// B-145 / B-052: a listener that cannot bind after the pre-check (two remotes
// sharing a port both pass CanListen) ends the client at once with exit 1 and
// the proxy's error: "tun: proxy#<remote>: tcp: listen tcp <addr>: bind: ...".
// The first remote still logs Listening.
//
// conformance:tags parity
func TestClientBindFailureNamesTheProxy(t *testing.T) {
	srv := harness.StartServer(t)
	port := harness.FreePort(t)
	first := fmt.Sprintf("127.0.0.1:%d:127.0.0.1:1", port)
	second := fmt.Sprintf("127.0.0.1:%d:127.0.0.1:2", port)
	r, out := failingClient(t, srv.Addr(), first, second)
	if r.Code != 1 {
		t.Fatalf("exit %d, want 1:\n%s", r.Code, out)
	}
	assertContains(t, "client logs", out,
		fmt.Sprintf("tun: proxy#127.0.0.1:%d=>1: Listening", port),
		fmt.Sprintf("tun: proxy#127.0.0.1:%d=>2: tcp: listen tcp 127.0.0.1:%d: bind: address already in use", port, port))
}

// B-145: when the exit side cannot reach the target it rejects the channel
// (share/tunnel/tunnel_out_ssh.go:66-76), and the client's listening proxy logs
// the refusal at info level under its conn logger
// (share/tunnel/tunnel_in_proxy.go:166,176).
//
// conformance:tags parity
func TestClientLogsStreamErrorWhenTheTargetRefuses(t *testing.T) {
	srv := harness.StartServer(t)
	port, closed := harness.FreePort(t), harness.FreePort(t)
	client := harness.StartClient(t, srv, fmt.Sprintf("127.0.0.1:%d:127.0.0.1:%d", port, closed))
	proxy := fmt.Sprintf("client: tun: proxy#127.0.0.1:%d=>%d", port, closed)
	client.WaitLog(t, proxy+": Listening", 5*time.Second)
	conn, err := net.Dial("tcp", fmt.Sprintf("127.0.0.1:%d", port))
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	client.WaitLog(t, fmt.Sprintf("%s: conn#1: Stream error: ssh: rejected: connect failed (\"dial tcp 127.0.0.1:%d: connect: connection refused\")", proxy, closed), 5*time.Second)
}

// B-145: the same line from the server's listening proxy for a reverse remote,
// under the session prefix.
//
// conformance:tags parity
func TestServerLogsStreamErrorWhenTheReverseTargetRefuses(t *testing.T) {
	srv := harness.StartServer(t, "--reverse")
	port, closed := harness.FreePort(t), harness.FreePort(t)
	harness.StartClient(t, srv, fmt.Sprintf("R:127.0.0.1:%d:127.0.0.1:%d", port, closed))
	proxy := fmt.Sprintf("session#1: tun: proxy#R:127.0.0.1:%d=>%d", port, closed)
	srv.WaitLog(t, proxy+": Listening", 5*time.Second)
	conn, err := net.Dial("tcp", fmt.Sprintf("127.0.0.1:%d", port))
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	srv.WaitLog(t, fmt.Sprintf("%s: conn#1: Stream error: ssh: rejected: connect failed (\"dial tcp 127.0.0.1:%d: connect: connection refused\")", proxy, closed), 5*time.Second)
}
