package harness

import (
	"fmt"
	"io"
	"math/rand/v2"
	"net"
	"os"
	"strconv"
	"sync"
	"testing"
	"time"
)

var (
	portMu   sync.Mutex
	portUsed = map[int]bool{}
)

// FreePort returns a port that was free a moment ago, for TCP and UDP on every local address,
// and that this process has not handed to a test still running. It picks from currentPool:
// CHISEL_PORT_RANGE (set by the matrix so concurrent combos cannot collide), else a default
// range outside the kernel's ephemeral range, so no kernel-chosen bind can take the port
// before the test binds it (crs-rpo). Either way it skips ports another live process has
// claimed (portclaim.go), so a second suite running on the same machine cannot be handed the
// same port, nor take one of this suite's while it is briefly unbound (a server restart).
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

// portPool is a range of ports FreePort picks from, less the ports in skipLo-skipHi.
type portPool struct{ lo, hi, skipLo, skipHi int }

// defaultPool is FreePort's pool without CHISEL_PORT_RANGE: 10000-19999, below the matrix's
// combo ranges (20000-29999) and the kernel's default ephemeral range on Linux, macOS and
// Windows, less any port this host's kernel would still pick.
func defaultPool() portPool {
	elo, ehi := ephemeralRange()
	return portPool{10000, 19999, elo, ehi}
}

// currentPool is CHISEL_PORT_RANGE=lo-hi when set, taken as given, else defaultPool.
func currentPool() portPool {
	var lo, hi int
	if _, err := fmt.Sscanf(os.Getenv("CHISEL_PORT_RANGE"), "%d-%d", &lo, &hi); err == nil && hi >= lo {
		return portPool{lo, hi, 0, -1}
	}
	return defaultPool()
}

// pick draws a port at random from the pool; false when it drew a skipped one.
func (pp portPool) pick() (int, bool) {
	p := pp.lo + rand.IntN(pp.hi-pp.lo+1)
	return p, p < pp.skipLo || p > pp.skipHi
}

func (pp portPool) String() string {
	if pp.skipLo > pp.skipHi {
		return fmt.Sprintf("%d-%d", pp.lo, pp.hi)
	}
	return fmt.Sprintf("%d-%d outside the kernel's ephemeral range %d-%d", pp.lo, pp.hi, pp.skipLo, pp.skipHi)
}

// reservePort finds a port as FreePort describes, marks it returned until the test ends, and
// hands back the listener that proved it free.
func reservePort(t testing.TB) net.Listener {
	t.Helper()
	pool := currentPool()
	portMu.Lock()
	defer portMu.Unlock()
	for range 1000 {
		p, ok := pool.pick()
		if !ok || portUsed[p] {
			continue
		}
		claim, ok := claimPort(p)
		if !ok {
			continue
		}
		if l, ok := probe(p); ok {
			portUsed[p] = true
			t.Cleanup(func() { releasePort(p, claim) })
			return l
		}
		releaseClaim(claim)
	}
	t.Fatalf("no free port in %s", pool)
	return nil
}

// releasePort returns port p to the pool, and gives up its claim, when the test it was handed
// to has ended: every process and listener the test started on it has been stopped by then.
func releasePort(p int, claim string) {
	portMu.Lock()
	defer portMu.Unlock()
	delete(portUsed, p)
	releaseClaim(claim)
}

// probe reports whether port p is free for every bind a test makes of it: TCP and UDP on the
// wildcard address, which a chisel server binds and which collides with a bind of p on any
// local address, and on 127.0.0.1. It returns a TCP listener on 127.0.0.1:p as proof.
func probe(p int) (net.Listener, bool) {
	for _, nw := range []string{"tcp", "udp"} {
		for _, host := range []string{"", "127.0.0.1"} {
			if !bindable(nw, net.JoinHostPort(host, strconv.Itoa(p))) {
				return nil, false
			}
		}
	}
	l, err := net.Listen("tcp", net.JoinHostPort("127.0.0.1", strconv.Itoa(p)))
	return l, err == nil
}

// bindable binds addr on network nw ("tcp" or "udp") and releases it at once.
func bindable(nw, addr string) bool {
	var c io.Closer
	var err error
	if nw == "tcp" {
		c, err = net.Listen(nw, addr)
	} else {
		c, err = net.ListenPacket(nw, addr)
	}
	if err != nil {
		return false
	}
	c.Close()
	return true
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
