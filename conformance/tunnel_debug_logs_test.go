package conformance_test

import (
	"fmt"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// roundTripLen is len("chisel-conformance-roundtrip"), what harness.AssertRoundTrip
// sends and receives, as share/tunnel formats it with sizestr.
const roundTripLen = "28B"

// splitRemote splits an echoRemote "127.0.0.1:<local>:<target host:port>".
func splitRemote(remote string) (local, target string) {
	parts := strings.SplitN(remote, ":", 3)
	return parts[0] + ":" + parts[1], parts[2]
}

// Debug-level tunnel lines of the server (share/tunnel/tunnel.go:70,99,101,
// 183,185; tunnel_out_ssh.go:93,110,119): "server: session#N: tun: ...".
//
// conformance:tags parity
func TestServerVerboseLogsTunnelLines(t *testing.T) {
	srv := harness.StartServer(t, "-v")
	remote := echoRemote(t)
	client := harness.StartClient(t, srv, remote)
	srv.WaitLog(t, "session#1: tun: Created", 5*time.Second)
	srv.WaitLog(t, "session#1: tun: SSH connected", 5*time.Second)
	local, _ := splitRemote(remote)
	harness.WaitPort(t, local, 5*time.Second)
	harness.AssertRoundTrip(t, local)
	srv.WaitLog(t, "session#1: tun: conn#1: Open [", 5*time.Second)
	srv.WaitLog(t, "sent "+roundTripLen+" received "+roundTripLen, 5*time.Second)
	srv.WaitLog(t, "Close [0/", 5*time.Second)
	client.Signal(t, syscall.SIGTERM)
	srv.WaitLog(t, "session#1: tun: SSH disconnected", 5*time.Second)
}

// Debug-level tunnel lines of the client (share/tunnel/tunnel_in_proxy.go:167,
// 182): "client: tun: proxy#<remote>: conn#N: Open" and "Close (sent … received …)".
//
// conformance:tags parity
func TestClientVerboseLogsTunnelLines(t *testing.T) {
	srv := harness.StartServer(t)
	remote := echoRemote(t)
	client := harness.StartClient(t, srv.Via("-v"), remote)
	client.WaitLog(t, "client: tun: Bound proxies", 5*time.Second)
	client.WaitLog(t, "client: tun: SSH connected", 5*time.Second)
	local, target := splitRemote(remote)
	port := target[strings.LastIndex(target, ":")+1:]
	harness.WaitPort(t, local, 5*time.Second)
	harness.AssertRoundTrip(t, local)
	client.WaitLog(t, "client: tun: proxy#"+local+"=>"+port+": conn#1: Open", 5*time.Second)
	client.WaitLog(t, ": Close (sent "+roundTripLen+" received "+roundTripLen+")", 5*time.Second)
}

// Reverse remotes run the same lines on the opposite sides: the server's proxy
// logs "proxy#R:<port>=>…: conn#N: Open/Close" and the client's tunnel logs
// "conn#N: Open [a/b]", "sent … received …" and "Close [a/b]".
//
// conformance:tags parity
func TestVerboseLogsReverseTunnelLines(t *testing.T) {
	srv := harness.StartServer(t, "-v", "--reverse")
	port := harness.FreePort(t)
	echo := harness.StartEcho(t)
	client := harness.StartClient(t, srv.Via("-v"), fmt.Sprintf("R:127.0.0.1:%d:%s", port, echo))
	srv.WaitLog(t, "session#1: tun: Bound proxies", 5*time.Second)
	local := fmt.Sprintf("127.0.0.1:%d", port)
	harness.WaitPort(t, local, 5*time.Second)
	harness.AssertRoundTrip(t, local)
	srv.WaitLog(t, fmt.Sprintf("session#1: tun: proxy#R:127.0.0.1:%d=>", port), 5*time.Second)
	srv.WaitLog(t, ": conn#1: Open", 5*time.Second)
	srv.WaitLog(t, ": Close (sent "+roundTripLen+" received "+roundTripLen+")", 5*time.Second)
	client.WaitLog(t, "client: tun: conn#1: Open [", 5*time.Second)
	client.WaitLog(t, "sent "+roundTripLen+" received "+roundTripLen, 5*time.Second)
	client.WaitLog(t, "Close [0/", 5*time.Second)
	client.Signal(t, syscall.SIGTERM)
	srv.WaitLog(t, "session#1: tun: SSH disconnected", 5*time.Second)
	srv.WaitLog(t, "session#1: tun: Unbound proxies", 5*time.Second)
}

// Without -v none of the tunnel debug lines appear.
//
// conformance:tags parity
func TestQuietOmitsTunnelDebugLines(t *testing.T) {
	srv := harness.StartServer(t)
	remote := echoRemote(t)
	client := harness.StartClient(t, srv, remote)
	local, _ := splitRemote(remote)
	harness.WaitPort(t, local, 5*time.Second)
	harness.AssertRoundTrip(t, local)
	client.Signal(t, syscall.SIGTERM)
	client.WaitExit(t, 5*time.Second)
	for name, logs := range map[string]string{"server": srv.Logs(), "client": client.Logs()} {
		for _, noisy := range []string{"Bound proxies", "SSH connected", "conn#1: Open", "Created"} {
			if strings.Contains(logs, noisy) {
				t.Fatalf("%s logged %q without -v:\n%s", name, noisy, logs)
			}
		}
	}
}
