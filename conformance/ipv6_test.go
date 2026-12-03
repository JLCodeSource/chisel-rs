package conformance_test

import (
	"fmt"
	"net"
	"net/http"
	"testing"
	"time"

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

// udpRoundTripFrom is udpRoundTripRetry from a socket of the given family
// ("udp4" or "udp6"), so a dual-stack listener is reached over each.
func udpRoundTripFrom(t *testing.T, network, addr, msg, want string) {
	t.Helper()
	deadline := time.Now().Add(5 * time.Second)
	for time.Now().Before(deadline) {
		conn, err := net.Dial(network, addr)
		if err != nil {
			t.Fatal(err)
		}
		conn.Write([]byte(msg))
		buf := make([]byte, 128)
		conn.SetReadDeadline(time.Now().Add(200 * time.Millisecond))
		n, err := conn.Read(buf)
		conn.Close()
		if err == nil && string(buf[:n]) == want {
			return
		}
		time.Sleep(20 * time.Millisecond)
	}
	t.Fatalf("%s %q did not round-trip to %q via %s", network, msg, want, addr)
}

// B-111: a UDP remote on the default wildcard host is dual-stack too (Go's
// net.ListenUDP("udp", 0.0.0.0:p), tunnel_in_proxy_udp.go:39), and each
// client is answered in its own family: an IPv4 client arrives on the
// dual-stack socket as ::ffff:a.b.c.d and must still get its reply.
//
// conformance:tags parity
func TestWildcardUDPListenersAcceptIPv6Clients(t *testing.T) {
	needIPv6Loopback(t)
	end := udpEcho(t, "udp4", "127.0.0.1:0")
	for _, reverse := range []bool{false, true} {
		name := map[bool]string{false: "forward", true: "reverse"}[reverse]
		t.Run(name, func(t *testing.T) {
			inbound := harness.FreePort(t)
			udpTunnel(t, nil, reverse, fmt.Sprintf("%d:127.0.0.1:%d/udp", inbound, end.Port))
			udpRoundTripFrom(t, "udp4", fmt.Sprintf("127.0.0.1:%d", inbound), "four", "four")
			udpRoundTripFrom(t, "udp6", fmt.Sprintf("[::1]:%d", inbound), "six", "six")
			udpRoundTripFrom(t, "udp4", fmt.Sprintf("127.0.0.1:%d", inbound), "again", "again")
		})
	}
}
