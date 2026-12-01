package conformance_test

import (
	"fmt"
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
