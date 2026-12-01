package conformance_test

import (
	"fmt"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

const portWait = 5 * time.Second

// Ported from test/e2e/base_test.go (TestBase, TestReverse), proxy_test.go
// (TODO placeholders: CONNECT and SOCKS5 proxy) and setup_test.go (the
// fileserver that appends "!" to the request body).

// conformance:tags mvp
func TestBase(t *testing.T) {
	file := harness.StartAppendServer(t)
	local := harness.FreePort(t)
	srv := harness.StartServer(t)
	harness.StartClient(t, srv, fmt.Sprintf("%d:%s", local, file.Port))
	harness.WaitPort(t, fmt.Sprintf("127.0.0.1:%d", local), portWait)
	if got := harness.Post(t, fmt.Sprintf("http://localhost:%d", local), "foo"); got != "foo!" {
		t.Fatalf("expected exclamation mark added, got %q", got)
	}
}

// conformance:tags mvp
func TestReverse(t *testing.T) {
	file := harness.StartAppendServer(t)
	local := harness.FreePort(t)
	srv := harness.StartServer(t, "--reverse")
	harness.StartClient(t, srv, fmt.Sprintf("R:%d:%s", local, file.Port))
	harness.WaitPort(t, fmt.Sprintf("127.0.0.1:%d", local), portWait)
	if got := harness.Post(t, fmt.Sprintf("http://localhost:%d", local), "foo"); got != "foo!" {
		t.Fatalf("expected exclamation mark added, got %q", got)
	}
}

// conformance:tags mvp
func TestMultipleRemotes(t *testing.T) {
	srv := harness.StartServer(t)
	var remotes []string
	var locals []string
	for i := 0; i < 3; i++ {
		echo := harness.StartEcho(t)
		l := harness.FreePort(t)
		remotes = append(remotes, fmt.Sprintf("127.0.0.1:%d:%s", l, echo))
		locals = append(locals, fmt.Sprintf("127.0.0.1:%d", l))
	}
	harness.StartClient(t, srv, remotes...)
	for _, l := range locals {
		harness.WaitPort(t, l, portWait)
		harness.AssertRoundTrip(t, l)
	}
}

// conformance:tags mvp
func TestMultipleRemotesMixedDirections(t *testing.T) {
	srv := harness.StartServer(t, "--reverse")
	fwdEcho, revEcho := harness.StartEcho(t), harness.StartEcho(t)
	fwd, rev := harness.FreePort(t), harness.FreePort(t)
	harness.StartClient(t, srv,
		fmt.Sprintf("127.0.0.1:%d:%s", fwd, fwdEcho),
		fmt.Sprintf("R:127.0.0.1:%d:%s", rev, revEcho))
	for _, p := range []int{fwd, rev} {
		a := fmt.Sprintf("127.0.0.1:%d", p)
		harness.WaitPort(t, a, portWait)
		harness.AssertRoundTrip(t, a)
	}
}

// conformance:tags mvp
func TestConcurrentConnectionsOneRemote(t *testing.T) {
	echo := harness.StartEcho(t)
	local := harness.FreePort(t)
	srv := harness.StartServer(t)
	harness.StartClient(t, srv, fmt.Sprintf("127.0.0.1:%d:%s", local, echo))
	a := fmt.Sprintf("127.0.0.1:%d", local)
	harness.WaitPort(t, a, portWait)
	done := make(chan struct{}, 8)
	for i := 0; i < 8; i++ {
		go func() { defer func() { done <- struct{}{} }(); harness.AssertRoundTrip(t, a) }()
	}
	for i := 0; i < 8; i++ {
		<-done
	}
}

// conformance:tags mvp
func TestViaHTTPConnectProxy(t *testing.T) {
	srv := harness.StartServer(t)
	px := harness.StartConnectProxy(t)
	harness.AssertTunnel(t, srv.Via("--proxy", "http://"+px.Addr))
	if px.Count() == 0 {
		t.Fatal("client did not use the CONNECT proxy")
	}
}

// conformance:tags mvp
func TestViaSocks5Proxy(t *testing.T) {
	srv := harness.StartServer(t)
	px := harness.StartSocks5Proxy(t)
	harness.AssertTunnel(t, srv.Via("--proxy", "socks5://"+px.Addr))
	if px.Count() == 0 {
		t.Fatal("client did not use the SOCKS5 proxy")
	}
}

// conformance:tags mvp
func TestStdioRemote(t *testing.T) {
	echo := harness.StartEcho(t)
	srv := harness.StartServer(t)
	c := harness.StartStdioClient(t, srv, "stdio:"+echo)
	c.AssertEcho(t, "hello over stdio")
}

// Go's runStdio keeps reopening the channel after it ends, as long as the
// client runs (share/tunnel/tunnel_in_proxy.go:113-123): when the target
// closes its connection, further stdin reaches a fresh connection.
//
// conformance:tags mvp
func TestStdioReopensChannelAfterTargetCloses(t *testing.T) {
	target := harness.StartOneShotEcho(t)
	srv := harness.StartServer(t)
	c := harness.StartStdioClient(t, srv, "stdio:"+target.Addr)
	c.AssertEcho(t, "first")
	deadline := time.Now().Add(15 * time.Second)
	for target.Conns() < 2 {
		if time.Now().After(deadline) {
			t.Fatalf("target saw %d connection(s), want a reopened channel", target.Conns())
		}
		c.Poke(t)
		time.Sleep(200 * time.Millisecond)
	}
}

// A reverse listener must be released when its client goes away, so a
// reconnecting client can bind the same port again (Go cancels the session
// errgroup, server/server_handler.go:160-175).
//
// conformance:tags mvp
func TestReverseListenerReleasedOnDisconnect(t *testing.T) {
	file := harness.StartAppendServer(t)
	local := harness.FreePort(t)
	srv := harness.StartServer(t, "--reverse")
	remote := fmt.Sprintf("R:%d:%s", local, file.Port)
	addr := fmt.Sprintf("127.0.0.1:%d", local)

	first := harness.StartClient(t, srv, remote)
	harness.WaitPort(t, addr, portWait)
	first.Stop()

	second := harness.StartClient(t, srv, remote)
	harness.WaitPort(t, addr, portWait)
	if got := harness.Post(t, fmt.Sprintf("http://localhost:%d", local), "foo"); got != "foo!" {
		t.Fatalf("expected exclamation mark added, got %q", got)
	}
	if second.Exited() {
		t.Fatalf("second client exited:\n%s", second.Logs())
	}
}
