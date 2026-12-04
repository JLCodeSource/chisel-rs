package harness

import (
	"fmt"
	"math/rand/v2"
	"net"
	"os"
	"sync"
	"testing"
	"time"
)

var (
	portMu   sync.Mutex
	portUsed = map[int]bool{}
)

// FreePort returns a TCP port on 127.0.0.1 that was free a moment ago and has
// not been returned before by this process. With CHISEL_PORT_RANGE=lo-hi (set
// by the matrix so concurrent combos cannot collide) it picks from that range,
// else it asks the kernel. Either way it skips ports another live process has
// claimed (portclaim.go), so a second suite running on the same machine cannot
// be handed the same port.
func FreePort(t testing.TB) int {
	t.Helper()
	l := reservePort(t)
	l.Close()
	return l.Addr().(*net.TCPAddr).Port
}

// listenLocal listens on a port as FreePort describes, closed at test cleanup, for the harness's
// own servers. A kernel-chosen port (127.0.0.1:0) could be one FreePort has handed out for a
// chisel process to bind later (crs-iq73). The listener is FreePort's own probe, kept open, so
// no other process can take the port first.
func listenLocal(t testing.TB) net.Listener {
	t.Helper()
	l := reservePort(t)
	t.Cleanup(func() { l.Close() })
	return l
}

// reservePort finds a port as FreePort describes, marks it returned, and hands back the
// listener that proved it free.
func reservePort(t testing.TB) net.Listener {
	t.Helper()
	candidate, where := func() int { return kernelFreePort(t) }, "from the kernel"
	var lo, hi int
	if _, err := fmt.Sscanf(os.Getenv("CHISEL_PORT_RANGE"), "%d-%d", &lo, &hi); err == nil && hi >= lo {
		candidate, where = func() int { return lo + rand.IntN(hi-lo+1) }, fmt.Sprintf("in %d-%d", lo, hi)
	}
	portMu.Lock()
	defer portMu.Unlock()
	for range 1000 {
		p := candidate()
		if portUsed[p] || !claimPort(p) {
			continue
		}
		if l, err := net.Listen("tcp", fmt.Sprintf("127.0.0.1:%d", p)); err == nil {
			portUsed[p] = true
			return l
		}
	}
	t.Fatalf("no free port %s", where)
	return nil
}

func kernelFreePort(t testing.TB) int {
	t.Helper()
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("free port: %v", err)
	}
	defer l.Close()
	return l.Addr().(*net.TCPAddr).Port
}

// TryWaitPort polls addr until it accepts a TCP connection or timeout.
func TryWaitPort(addr string, timeout time.Duration) error {
	deadline := time.Now().Add(timeout)
	for {
		c, err := net.DialTimeout("tcp", addr, 200*time.Millisecond)
		if err == nil {
			c.Close()
			return nil
		}
		if time.Now().After(deadline) {
			return fmt.Errorf("timed out after %s waiting for %s: %w", timeout, addr, err)
		}
		time.Sleep(25 * time.Millisecond)
	}
}

// PortWait is how long tests wait for a tunnel's local end to listen.
const PortWait = 5 * time.Second

// WaitPort fails the test if addr does not accept connections within timeout.
func WaitPort(t testing.TB, addr string, timeout time.Duration) {
	t.Helper()
	if err := TryWaitPort(addr, timeout); err != nil {
		t.Fatal(err)
	}
}

// RequireSecondLoopback skips the test when 127.0.0.2 is not a local address. Linux routes all
// of 127.0.0.0/8 to lo; macOS configures only 127.0.0.1 on lo0, so dialing 127.0.0.2 there times
// out (docs/conformance-platforms.md). It probes by listening, not by OS name.
func RequireSecondLoopback(t testing.TB) {
	t.Helper()
	l, err := net.Listen("tcp", "127.0.0.2:0")
	if err != nil {
		t.Skipf("127.0.0.2 is not a local address on this host (macOS has only 127.0.0.1 on lo0): %v", err)
	}
	l.Close()
}

// ephemeralRange is the kernel's ephemeral port range, the ports it picks for a bind to port 0
// and for the local end of an outgoing connection: Linux's ip_local_port_range, else the IANA
// range that macOS and Windows use by default.
func ephemeralRange() (lo, hi int) {
	b, err := os.ReadFile("/proc/sys/net/ipv4/ip_local_port_range")
	if err == nil {
		if _, err := fmt.Sscanf(string(b), "%d %d", &lo, &hi); err == nil && hi >= lo {
			return lo, hi
		}
	}
	return 49152, 65535
}
