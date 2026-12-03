package conformance_test

// Multi-hop chains built only from what Go chisel already does (crs-10g.9 phase 1, see
// docs/chaining.md): a later client reaches its server through an earlier client's
// local or SOCKS remote (--proxy socks5://), a client sits behind an HTTP CONNECT proxy,
// and a reverse SOCKS listener on one server is reached through another. Every hop is a
// separate chisel process of the combo's implementation.

import (
	"fmt"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// through returns a copy of s whose clients connect to 127.0.0.1:port instead: a local
// remote of an earlier hop that forwards to s.
func through(s *harness.Server, port int) *harness.Server {
	c := *s
	c.Port = port
	return &c
}

// socksHop starts a server with --socks5 and a client giving it a SOCKS remote on a free
// local port, optionally through proxy, and returns that port's address.
func socksHop(t *testing.T, proxy string) string {
	t.Helper()
	srv := harness.StartServer(t, "--socks5")
	if proxy != "" {
		srv = srv.Via("--proxy", proxy)
	}
	port := harness.FreePort(t)
	harness.StartClient(t, srv, fmt.Sprintf("127.0.0.1:%d:socks", port))
	return fmt.Sprintf("127.0.0.1:%d", port)
}

// app -> client C2 -> [local remote of C1 -> server A] -> server B -> echo: the second
// client connects to its server through the first client's forward remote.
//
// conformance:tags viable
func TestChainThroughALocalRemote(t *testing.T) {
	a := harness.StartServer(t)
	b := harness.StartServer(t)
	hop := harness.FreePort(t)
	harness.StartClient(t, a, fmt.Sprintf("127.0.0.1:%d:127.0.0.1:%d", hop, b.Port))
	remote := echoRemote(t)
	harness.StartClient(t, through(b, hop), remote)
	local, _ := splitRemote(remote)
	harness.AssertRoundTrip(t, local)
}

// app -> C2 --proxy socks5://(C1's SOCKS remote) -> server A's SOCKS -> server B -> echo.
//
// conformance:tags viable
func TestChainThroughASocksRemote(t *testing.T) {
	socks := socksHop(t, "")
	b := harness.StartServer(t)
	remote := echoRemote(t)
	harness.StartClient(t, b.Via("--proxy", "socks5://"+socks), remote)
	local, _ := splitRemote(remote)
	harness.AssertRoundTrip(t, local)
}

// Three hops: each client reaches the next server through the previous hop's SOCKS
// remote (A, then B), and the last one forwards to the target.
//
// conformance:tags viable
func TestChainThreeHopsTCP(t *testing.T) {
	first := socksHop(t, "")
	second := socksHop(t, "socks5://"+first)
	c := harness.StartServer(t)
	remote := echoRemote(t)
	harness.StartClient(t, c.Via("--proxy", "socks5://"+second), remote)
	local, _ := splitRemote(remote)
	harness.AssertRoundTrip(t, local)
}

// A UDP remote on the last client of a two-hop chain: the datagrams ride the chained TCP
// connections and leave as UDP at server B.
//
// conformance:tags viable
func TestChainUDPThroughTwoHops(t *testing.T) {
	end, _ := udpServe(t, "udp4", "127.0.0.1:0", func(b []byte) []byte { return append(b, b...) })
	socks := socksHop(t, "")
	b := harness.StartServer(t)
	inbound := harness.FreePort(t)
	harness.StartClient(t, b.Via("--proxy", "socks5://"+socks), fmt.Sprintf("127.0.0.1:%d:127.0.0.1:%d/udp", inbound, end.Port))
	udpRoundTripRetry(t, fmt.Sprintf("127.0.0.1:%d", inbound), "two", "twotwo")
}

// The same across three hops.
//
// conformance:tags viable
func TestChainUDPThroughThreeHops(t *testing.T) {
	end, _ := udpServe(t, "udp4", "127.0.0.1:0", func(b []byte) []byte { return append(b, b...) })
	first := socksHop(t, "")
	second := socksHop(t, "socks5://"+first)
	c := harness.StartServer(t)
	inbound := harness.FreePort(t)
	harness.StartClient(t, c.Via("--proxy", "socks5://"+second), fmt.Sprintf("127.0.0.1:%d:127.0.0.1:%d/udp", inbound, end.Port))
	udpRoundTripRetry(t, fmt.Sprintf("127.0.0.1:%d", inbound), "three", "threethree")
}

// A first hop that is itself behind an HTTP CONNECT proxy, then a SOCKS hop: --proxy
// http:// on one client and --proxy socks5:// on the next.
//
// conformance:tags viable
func TestChainBehindAnHTTPProxyThenASocksHop(t *testing.T) {
	proxy := harness.StartConnectProxy(t)
	socks := socksHop(t, "http://"+proxy.Addr)
	b := harness.StartServer(t)
	remote := echoRemote(t)
	harness.StartClient(t, b.Via("--proxy", "socks5://"+socks), remote)
	local, _ := splitRemote(remote)
	harness.AssertRoundTrip(t, local)
	if proxy.Count() == 0 {
		t.Fatal("the first hop did not go through the HTTP proxy")
	}
}

// Reverse SOCKS through two servers: client X, inside a network, gives server B a reverse
// SOCKS listener (R:…:socks, exit at X); client Y forwards a local port to it through
// server A. A SOCKS client at Y's port reaches the target from X's side.
//
// conformance:tags viable
func TestChainReverseSocksThroughTwoServers(t *testing.T) {
	file := harness.StartAppendServer(t)
	b := harness.StartServer(t, "--reverse")
	rsocks := harness.FreePort(t)
	harness.StartClient(t, b, fmt.Sprintf("R:127.0.0.1:%d:socks", rsocks))
	b.WaitLog(t, fmt.Sprintf("proxy#R:127.0.0.1:%d=>socks: Listening", rsocks), 5*time.Second)
	a := harness.StartServer(t)
	local := harness.FreePort(t)
	harness.StartClient(t, a, fmt.Sprintf("127.0.0.1:%d:127.0.0.1:%d", local, rsocks))
	assertSocksPost(t, fmt.Sprintf("127.0.0.1:%d", local), file)
}
