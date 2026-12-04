package harness

import (
	"fmt"
	"net"
	"testing"
)

// FreePort probes a port and a chisel process binds it later. Any bind the kernel chooses the
// port for (port 0, or the local end of an outgoing connection) can take it in between, and
// the kernel draws those from its ephemeral range (crs-rpo). Outside the matrix, with no
// CHISEL_PORT_RANGE, FreePort must therefore never hand out a port in that range.
func TestFreePortWithoutARangeStaysOutOfTheKernelsEphemeralRange(t *testing.T) {
	t.Setenv("CHISEL_PORT_RANGE", "")
	t.Setenv("CHISEL_PORT_CLAIMS", t.TempDir())
	lo, hi := ephemeralRange()
	for range 200 {
		if p := FreePort(t); p >= lo && p <= hi {
			t.Fatalf("FreePort returned %d, inside the kernel's ephemeral range %d-%d", p, lo, hi)
		}
	}
}

// A chisel server binds the wildcard address, not 127.0.0.1, so a port some other process
// holds on another local address is no use to it ("bind: address already in use", crs-rpo:
// a VPN daemon holds one such port on this laptop). FreePort must skip it. 127.0.0.2 stands
// in for the other address.
func TestFreePortSkipsAPortHeldOnAnotherLocalAddress(t *testing.T) {
	RequireSecondLoopback(t)
	assertSkipsHeldPort(t, func(t *testing.T, p int) func() {
		l, err := net.Listen("tcp", fmt.Sprintf("127.0.0.2:%d", p))
		if err != nil {
			t.Fatal(err)
		}
		return func() { l.Close() }
	})
}

// Tests hand FreePort's ports to UDP listeners too (udp remotes). A port another socket holds
// for UDP fails those ("Client cannot listen on 127.0.0.1:<port>/udp", crs-n2m), so FreePort
// must skip it even though its TCP side is free.
func TestFreePortSkipsAPortHeldForUDP(t *testing.T) {
	assertSkipsHeldPort(t, func(t *testing.T, p int) func() {
		c, err := net.ListenPacket("udp", fmt.Sprintf("127.0.0.1:%d", p))
		if err != nil {
			t.Fatal(err)
		}
		return func() { c.Close() }
	})
}

// assertSkipsHeldPort narrows FreePort's pool to two ports, has hold occupy the lower one, and
// requires FreePort to hand out the upper. Ten rounds of random picks all avoiding the held
// port by luck is a 1-in-1024 chance.
func assertSkipsHeldPort(t *testing.T, hold func(t *testing.T, p int) (release func())) {
	t.Helper()
	t.Setenv("CHISEL_PORT_CLAIMS", t.TempDir())
	for range 10 {
		p := freePair(t)
		release := hold(t, p)
		t.Setenv("CHISEL_PORT_RANGE", fmt.Sprintf("%d-%d", p, p+1))
		got := FreePort(t)
		release()
		if got != p+1 {
			t.Fatalf("FreePort returned %d, which another socket holds", got)
		}
	}
}

// The claim and listener tests narrow FreePort's pool to ports they found free. A port in the
// kernel's ephemeral range can be taken by another process's kernel-chosen bind before the
// test uses it, failing the test on a busy machine for a reason it does not check (crs-ks5),
// so the pairs they pick lie outside that range.
func TestTestPortPairsStayOutOfTheKernelsEphemeralRange(t *testing.T) {
	lo, hi := ephemeralRange()
	for range 50 {
		if p := freePair(t); p+1 >= lo && p <= hi {
			t.Fatalf("freePair returned %d-%d, which overlaps the kernel's ephemeral range %d-%d", p, p+1, lo, hi)
		}
	}
}

// FreePort's pool is finite (10000 ports by default) and `go test -count=N` reruns a suite in
// one process, so a port must come back to the pool once the test it was handed to has ended,
// claim included; until then it is never handed out again. With the pool narrowed to one
// port, a second test gets the port the first one held.
func TestFreePortReusesAPortOnceItsTestHasEnded(t *testing.T) {
	t.Setenv("CHISEL_PORT_CLAIMS", t.TempDir())
	p := freePair(t)
	t.Setenv("CHISEL_PORT_RANGE", fmt.Sprintf("%d-%d", p, p))
	for i := range 2 {
		t.Run(fmt.Sprint(i), func(t *testing.T) {
			if got := FreePort(t); got != p {
				t.Fatalf("FreePort returned %d, want %d, the one port in its pool", got, p)
			}
		})
	}
}
