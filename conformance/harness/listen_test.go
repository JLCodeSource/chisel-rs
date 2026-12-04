package harness

import (
	"fmt"
	"net"
	"net/http"
	"strconv"
	"testing"
)

// A test hands a FreePort port to a chisel process, which binds it later; the port is free
// until then. A harness listener that asks the kernel for any port can be given that same
// one, and the chisel process then fails to listen (crs-iq73, TestMultipleRemotes). So the
// harness's own listeners draw from FreePort's pool, which never repeats a port. With the
// pool narrowed to two ports and one handed out, StartEcho must listen on the other.
func TestStartEchoNeverTakesAPortFreePortHandedOut(t *testing.T) {
	assertListensBesideHandedOut(t, func(t *testing.T) int { return portOf(t, StartEcho(t)) })
}

// The same holds for every harness listener, not just StartEcho.
func TestHarnessListenersNeverTakeAPortFreePortHandedOut(t *testing.T) {
	for name, start := range map[string]func(t *testing.T) int{
		"StartHTTP":           func(t *testing.T) int { return portOf(t, StartHTTP(t, http.NotFoundHandler())) },
		"StartOneShotEcho":    func(t *testing.T) int { return portOf(t, StartOneShotEcho(t).Addr) },
		"StartSilentListener": func(t *testing.T) int { return StartSilentListener(t) },
		"StartStalledWSServer": func(t *testing.T) int {
			port, _ := StartStalledWSServer(t)
			return port
		},
		"StartFreezableProxy": func(t *testing.T) int { return StartFreezableProxy(t, "127.0.0.1:1").Port },
	} {
		t.Run(name, func(t *testing.T) { assertListensBesideHandedOut(t, start) })
	}
}

// assertListensBesideHandedOut narrows FreePort's pool to two free ports, has FreePort hand
// one out, and requires start's listener to be on the other.
func assertListensBesideHandedOut(t *testing.T, start func(t *testing.T) int) {
	t.Helper()
	// Claims of the machine's other suites, and ports this process has already returned, would
	// leave the two-port pool short; the claim tests isolate their claims the same way.
	t.Setenv("CHISEL_PORT_CLAIMS", t.TempDir())
	lo := unusedPair(t)
	t.Setenv("CHISEL_PORT_RANGE", fmt.Sprintf("%d-%d", lo, lo+1))
	handed := FreePort(t)
	if port, want := start(t), 2*lo+1-handed; port != want {
		t.Fatalf("the listener is on %d; FreePort handed out %d from its pool %d-%d, so the listener should have the other port, %d", port, handed, lo, lo+1, want)
	}
}

// unusedPair is freePair for two ports this process has not returned from FreePort.
func unusedPair(t *testing.T) int {
	t.Helper()
	for range 100 {
		lo := freePair(t)
		portMu.Lock()
		used := portUsed[lo] || portUsed[lo+1]
		portMu.Unlock()
		if !used {
			return lo
		}
	}
	t.Fatal("no free port pair this process has not returned")
	return 0
}

func portOf(t *testing.T, addr string) int {
	t.Helper()
	_, p, err := net.SplitHostPort(addr)
	if err != nil {
		t.Fatal(err)
	}
	port, _ := strconv.Atoi(p)
	return port
}
