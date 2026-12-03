package conformance_test

import (
	"fmt"
	"net"
	"net/http"
	"testing"

	"github.com/jpillora/chisel/conformance/harness"
)

// needIPv6Loopback skips the test on hosts without an IPv6 loopback.
func needIPv6Loopback(t *testing.T) {
	t.Helper()
	l, err := net.Listen("tcp6", "[::1]:0")
	if err != nil {
		t.Skipf("no IPv6 loopback on this host: %v", err)
	}
	l.Close()
}

// B-111: a listener on the default wildcard host is dual-stack, so an IPv6
// client (::1) reaches it. Go's net.Listen("tcp", "0.0.0.0:p") opens an
// AF_INET6 socket with IPV6_V6ONLY=0 for a wildcard address
// (net/ipsock_posix.go favoriteAddrFamily); this holds for a forward remote's
// local listener (tunnel_in_proxy.go), a reverse remote's listener on the
// server, and the server's own listener (--host 0.0.0.0).
//
// conformance:tags parity
func TestWildcardListenersAcceptIPv6Clients(t *testing.T) {
	needIPv6Loopback(t)
	echo := harness.StartEcho(t)
	t.Run("forward", func(t *testing.T) {
		srv := harness.StartServer(t)
		port := harness.FreePort(t)
		harness.StartClient(t, srv, fmt.Sprintf("%d:%s", port, echo))
		addr := fmt.Sprintf("[::1]:%d", port)
		harness.WaitPort(t, addr, harness.PortWait)
		harness.AssertRoundTrip(t, addr)
	})
	t.Run("reverse", func(t *testing.T) {
		srv := harness.StartServer(t, "--reverse")
		port := harness.FreePort(t)
		harness.StartClient(t, srv, fmt.Sprintf("R:%d:%s", port, echo))
		addr := fmt.Sprintf("[::1]:%d", port)
		harness.WaitPort(t, addr, harness.PortWait)
		harness.AssertRoundTrip(t, addr)
	})
	t.Run("server", func(t *testing.T) {
		srv := harness.StartServer(t)
		r := harness.Get(t, fmt.Sprintf("http://[::1]:%d/health", srv.Port))
		if r.Status != http.StatusOK {
			t.Fatalf("/health over IPv6: %+v", r)
		}
	})
}
