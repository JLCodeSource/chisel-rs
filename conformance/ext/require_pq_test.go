package ext_test

// --require-pq (crs-nuc5): a chisel-rs side restricted to the hybrid post-quantum key
// exchange still connects to Go chisel, whose x/crypto offers mlkem768x25519-sha256, and to
// chisel-rs. The restriction is local: nothing of it reaches the peer.

import (
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// kexLine is the chisel-rs client's log line for the negotiated SSH key exchange.
const kexLine = "SSH key exchange: mlkem768x25519-sha256"

// A chisel-rs client with --require-pq against a Go server: the Go server agrees to the
// hybrid, tunnels work, and the client logs the algorithm.
func TestExtFallbackRequirePQClientGoServer(t *testing.T) {
	harness.RequireCombo(t, "rust", "go")
	srv := harness.StartServer(t)
	c := tunnelVia(t, srv.Via(harness.Extended("rust", "-v", "--require-pq")...))
	c.WaitLog(t, kexLine, 5*time.Second)
}

// A Go client against a chisel-rs server with --require-pq: Go offers the hybrid first
// (x/crypto), so the restricted server accepts it, and logs it.
func TestExtFallbackRequirePQServerGoClient(t *testing.T) {
	harness.RequireCombo(t, "go", "rust")
	srv := harness.StartServer(t, harness.Extended("rust", "-v", "--require-pq")...)
	tunnelVia(t, srv)
	srv.WaitLog(t, kexLine, 5*time.Second)
}

// Both sides chisel-rs with --require-pq.
func TestExtRequirePQBothEnds(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	srv := harness.StartServer(t, harness.Extended("rust", "-v", "--require-pq")...)
	c := tunnelVia(t, srv.Via(harness.Extended("rust", "-v", "--require-pq")...))
	c.WaitLog(t, kexLine, 5*time.Second)
	srv.WaitLog(t, kexLine, 5*time.Second)
}

// --require-pq is an extension flag: without --extended the client refuses it.
func TestExtRequirePQNeedsExtended(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	srv := harness.StartServer(t)
	remote, _ := echoRemote(t)
	c := harness.SpawnClient(t, srv.Via("--require-pq"), remote)
	if code := c.WaitExit(t, 20*time.Second); code == 0 {
		t.Fatalf("the client accepted --require-pq without --extended:\n%s", c.Logs())
	}
}
