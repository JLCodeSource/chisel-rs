package e2e

import (
	"strings"
	"testing"
)

// The clients' local ports.
const (
	local1 = "127.0.0.1:9001"
	local2 = "127.0.0.1:9002"
	socks  = "127.0.0.1:1080"
)

// targets reachable from nowhere the client is: name, and the hops it is behind.
var targets = []struct {
	name string
	hops int
}{{"target-a", 1}, {"target-b", 2}, {"target-c", 3}}

// ipsOf is a container's addresses.
func ipsOf(t *testing.T, svc string) []string {
	t.Helper()
	return strings.Fields(must(t, svc, "probe", "ips"))
}

// The negative control: the client has no way to a target but a tunnel. It fails by name and by
// address; a hop reaches its own neighbour, so the check itself works.
func TestNegativeControlTheClientCannotReachATarget(t *testing.T) {
	for _, target := range targets {
		for _, addr := range append([]string{target.name}, ipsOf(t, target.name)...) {
			out, err := run("client", "probe", "tcp", "-wait", "2s", "-expect", target.name, addr+":7000")
			if err == nil {
				t.Errorf("the client reached %s at %s directly:\n%s", target.name, addr, out)
			}
		}
	}
	// The check works: hop1 reaches target-a, hop2 target-b, hop3 target-c.
	must(t, "hop1", "probe", "tcp", "-expect", "target-a", "target-a:7000")
	must(t, "hop2", "probe", "tcp", "-expect", "target-b", "target-b:7000")
	must(t, "hop3", "probe", "tcp", "-expect", "target-c", "target-c:7000")
}

// The hops are the only way: the client sees the first hop, and none of the others.
func TestNegativeControlTheClientSeesOnlyTheFirstHop(t *testing.T) {
	must(t, "client", "probe", "dial", "hop1:8080")
	for _, hop := range []string{"hop2", "hop2-go", "hop3"} {
		if out, err := run("client", "probe", "dial", "-wait", "2s", hop+":8080"); err == nil {
			t.Errorf("the client reached %s directly:\n%s", hop, out)
		}
	}
}

// A forward remote through one hop: the client's local port reaches target-a, which only the
// hop can.
func TestForwardThroughOneHop(t *testing.T) {
	process(t, "client", "fwd", rust("hop1:8080 "+local1+":target-a:7000"))
	must(t, "client", "probe", "tcp", "-expect", "target-a", local1)
	process(t, "client", "fwdudp", rust("hop1:8080 127.0.0.1:9003:target-a:7001/udp"))
	must(t, "client", "probe", "udp", "-expect", "target-a", "127.0.0.1:9003")
}

// A reverse remote through one hop: the hop listens, and what it forwards is the client's own
// service, reached from the hop's other network (where the client is not).
func TestReverseRemoteThroughOneHop(t *testing.T) {
	process(t, "client", "echo", "probe serve client-local")
	process(t, "client", "rev", rust("hop1:8080 R:0.0.0.0:9005:127.0.0.1:7000"))
	must(t, "hop1", "probe", "tcp", "-expect", "client-local", "127.0.0.1:9005")
	// target-a is on transit-a, not the edge: it reaches the client's service only through hop1.
	must(t, "target-a", "probe", "tcp", "-expect", "client-local", "hop1:9005")
}

// SOCKS5 through one hop: TCP and UDP exit at the hop, which resolves target-a's name.
func TestSocksThroughOneHop(t *testing.T) {
	process(t, "client", "socks", rust("hop1:8080 "+socks+":udpsocks"))
	must(t, "client", "probe", "socks-tcp", "-expect", "target-a", socks, "target-a:7000")
	must(t, "client", "probe", "socks-udp", "-expect", "target-a", socks, "target-a:7001")
}

// One command across two hops and across three: the client reaches the target behind them.
func TestChainAcrossTwoHops(t *testing.T) {
	process(t, "client", "chain2", rust("--chain http://hop1:8080 http://hop2:8080 "+local1+":target-b:7000 127.0.0.1:9004:target-b:7001/udp"))
	must(t, "client", "probe", "tcp", "-expect", "target-b", local1)
	must(t, "client", "probe", "udp", "-expect", "target-b", "127.0.0.1:9004")
}

func TestChainAcrossThreeHops(t *testing.T) {
	process(t, "client", "chain3", rust("--chain http://hop1:8080,http://hop2:8080 http://hop3:8080 "+local1+":target-c:7000 127.0.0.1:9004:target-c:7001/udp"))
	must(t, "client", "probe", "tcp", "-expect", "target-c", local1)
	must(t, "client", "probe", "udp", "-expect", "target-c", "127.0.0.1:9004")
}

// A Go reference server in the middle of the chain, on the plain protocol: the second hop has
// no extensions, and the chain still crosses it.
func TestChainThroughAGoHop(t *testing.T) {
	process(t, "client", "chaingo", rust("--chain http://hop1:8080,http://hop2-go:8080 http://hop3:8080 "+local1+":target-c:7000"))
	must(t, "client", "probe", "tcp", "-expect", "target-c", local1)
}

// A Go client with the plain protocol across two hops: SOCKS chaining through hop1, the way
// docs/chaining.md does for a chain of clients of any implementation.
func TestPlainChainThroughAGoHop(t *testing.T) {
	process(t, "client", "hop1socks", "chisel-go client hop1:8080 127.0.0.1:1081:socks")
	process(t, "client", "plain", "chisel-go client --proxy socks5://127.0.0.1:1081 hop2-go:8080 "+local2+":target-b:7000")
	must(t, "client", "probe", "tcp", "-expect", "target-b", local2)
}
