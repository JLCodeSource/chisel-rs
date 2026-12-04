package harness

import (
	"fmt"
	"net"
	"strconv"
	"testing"
)

// twoFreePorts returns lo such that lo and lo+1 can both be listened on now.
func twoFreePorts(t *testing.T) int {
	t.Helper()
	for range 100 {
		lo := kernelFreePort(t)
		if l, err := net.Listen("tcp", fmt.Sprintf("127.0.0.1:%d", lo+1)); err == nil {
			l.Close()
			return lo
		}
	}
	t.Fatal("no two adjacent free ports")
	return 0
}

// A test hands a FreePort port to a chisel process, which binds it later; the port is free
// until then. A harness listener that asks the kernel for any port can be given that same
// one, and the chisel process then fails to listen (crs-iq73, TestMultipleRemotes). So the
// harness's own listeners draw from FreePort's pool, which never repeats a port. With the
// pool narrowed to two ports and one handed out, StartEcho must listen on the other.
func TestStartEchoNeverTakesAPortFreePortHandedOut(t *testing.T) {
	lo := twoFreePorts(t)
	t.Setenv("CHISEL_PORT_RANGE", fmt.Sprintf("%d-%d", lo, lo+1))
	handed := FreePort(t)
	_, p, _ := net.SplitHostPort(StartEcho(t))
	port, _ := strconv.Atoi(p)
	if want := 2*lo + 1 - handed; port != want {
		t.Fatalf("StartEcho listens on %d; FreePort handed out %d from its pool %d-%d, so the echo server should have the other port, %d", port, handed, lo, lo+1, want)
	}
}
