package conformance_test

import (
	"fmt"
	"net"
	"regexp"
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
	assertProxyLogsRefusal(t, client, fmt.Sprintf("client: tun: proxy#127.0.0.1:%d=>%d", port, closed), port, closed)
}

// B-145: the same line from the server's listening proxy for a reverse remote,
// under the session prefix.
//
// conformance:tags parity
func TestServerLogsStreamErrorWhenTheReverseTargetRefuses(t *testing.T) {
	srv := harness.StartServer(t, "--reverse")
	port, closed := harness.FreePort(t), harness.FreePort(t)
	harness.StartClient(t, srv, fmt.Sprintf("R:127.0.0.1:%d:127.0.0.1:%d", port, closed))
	assertProxyLogsRefusal(t, srv.Proc, fmt.Sprintf("session#1: tun: proxy#R:127.0.0.1:%d=>%d", port, closed), port, closed)
}

// crs-9iy: a stdio remote runs each pass through the same Proxy.pipeRemote as
// a TCP listener (share/tunnel/tunnel_in_proxy.go:113-123,158-183), so with -v
// the client logs "conn#N: Open" and "conn#N: Close (sent X received Y)" under
// the stdio proxy, numbering the passes 1, 2, ... When the one-shot target
// closes the first channel, a later stdin byte ends pass 1 and opens pass 2.
// How many pokes pass 1 sent before its channel closed is a race, so only the
// received count is fixed.
//
// conformance:tags parity
func TestStdioClientLogsConnOpenAndClose(t *testing.T) {
	target, c, proxy := startVerboseStdioPass(t)
	deadline := time.Now().Add(10 * time.Second)
	for target.Conns() < 2 {
		if time.Now().After(deadline) {
			t.Fatalf("target saw %d connection(s), want a second pass", target.Conns())
		}
		c.Poke(t)
		time.Sleep(200 * time.Millisecond)
	}
	c.WaitLog(t, proxy+": conn#2: Open", 5*time.Second)
	closed := regexp.MustCompile(regexp.QuoteMeta(proxy+": conn#1: Close (sent ") + `\d+B received 5B\)`)
	if !closed.MatchString(c.Logs()) {
		t.Fatalf("no %q line in the stdio client log", closed)
	}
}

// crs-9iy: a stdio pass whose channel the server refuses logs Go's info-level
// "conn#N: Stream error: ..." under the stdio proxy, and the next pass takes
// the next number (share/tunnel/tunnel_in_proxy.go:113-123,174-177).
//
// conformance:tags parity
func TestStdioClientLogsStreamErrorPerPass(t *testing.T) {
	srv := harness.StartServer(t)
	port := harness.FreePort(t)
	c := harness.StartStdioClient(t, srv, fmt.Sprintf("stdio:127.0.0.1:%d", port))
	refused := streamRefused(t, port)
	proxy := fmt.Sprintf("client: tun: proxy#stdio=>%d", port)
	c.WaitLog(t, proxy+": conn#1: "+refused, 10*time.Second)
	c.WaitLog(t, proxy+": conn#2: "+refused, 10*time.Second)
}

// assertProxyLogsRefusal waits for the listening proxy named proxy (on port,
// targeting the closed port) to log Listening, connects to it, and waits for
// its "conn#1: Stream error" line for the exit side's refused dial.
func assertProxyLogsRefusal(t *testing.T, p *harness.Proc, proxy string, port, closed int) {
	t.Helper()
	p.WaitLog(t, proxy+": Listening", 5*time.Second)
	conn, err := net.Dial("tcp", fmt.Sprintf("127.0.0.1:%d", port))
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	p.WaitLog(t, proxy+": conn#1: "+streamRefused(t, closed), 5*time.Second)
}

// streamRefused is the text Go's listening proxy logs after "conn#N: " when
// the exit side rejects the channel because nothing listens on 127.0.0.1:port
// (ssh.OpenChannelError quotes the reject reason).
func streamRefused(t *testing.T, port int) string {
	t.Helper()
	return fmt.Sprintf("Stream error: ssh: rejected: connect failed (%q)", refusedDial(t, port))
}

// crs-1xx: Go's Proxy.listen does nothing for a stdio remote
// (share/tunnel/tunnel_in_proxy.go:47-48), so unlike a TCP or UDP remote it
// never logs "tun: proxy#stdio=>...: Listening", even with -v. The first pass
// opening shows the remotes are bound, after which the line would be there.
//
// conformance:tags parity
func TestStdioClientLogsNoListeningLine(t *testing.T) {
	_, c, proxy := startVerboseStdioPass(t)
	if strings.Contains(c.Logs(), proxy+": Listening") {
		t.Fatalf("stdio client logged %q, which Go never does:\n%s", proxy+": Listening", c.Logs())
	}
}

// startVerboseStdioPass starts a -v client whose stdio remote targets a
// one-shot echo, and waits until its first pass has echoed and logged
// "conn#1: Open". It returns the target, the client, and the stdio proxy's
// log prefix.
func startVerboseStdioPass(t *testing.T) (*harness.OneShotEcho, *harness.StdioClient, string) {
	t.Helper()
	target := harness.StartOneShotEcho(t)
	srv := harness.StartServer(t)
	c := harness.StartStdioClient(t, srv.Via("-v"), "stdio:"+target.Addr)
	c.AssertEcho(t, "first")
	proxy := "client: tun: proxy#stdio=>" + portOf(t, target.Addr)
	c.WaitLog(t, proxy+": conn#1: Open", 5*time.Second)
	return target, c, proxy
}

// portOf is the port of a host:port address. Go's Remote.String drops a
// 127.0.0.1 host, so a proxy for one is named by its port alone.
func portOf(t *testing.T, addr string) string {
	t.Helper()
	_, port, err := net.SplitHostPort(addr)
	if err != nil {
		t.Fatal(err)
	}
	return port
}
