package conformance_test

import (
	"fmt"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// Default and zero keepalive behaviour (B-028, B-044). The fast tests prove
// the cadence with a short --keepalive; these pin the real defaults.

// Without --keepalive the client pings every 25s: nothing in the first 20s,
// a ping by ~30s. Observed through a fake server peer.
//
// conformance:tags viable
func TestSlowClientDefaultKeepaliveIs25s(t *testing.T) {
	harness.RequireSlow(t)
	fake := harness.StartFakeServer(t)
	harness.StartClient(t, fake.Server(), fmt.Sprintf("127.0.0.1:%d:127.0.0.1:9", harness.FreePort(t)))
	time.Sleep(20 * time.Second)
	if n := fake.Pings(); n != 0 {
		t.Fatalf("client pinged %d times within 20s; default keepalive is 25s", n)
	}
	waitFor(t, 10*time.Second, "the first default-interval client ping", func() bool { return fake.Pings() >= 1 })
}

// Without --keepalive the server pings an authenticated session every 25s.
//
// conformance:tags viable
func TestSlowServerDefaultKeepaliveIs25s(t *testing.T) {
	harness.RequireSlow(t)
	srv := harness.StartServer(t)
	c := harness.DialSSHPeer(t, srv.Port, "", "", true)
	c.SendConfig(t, idleRemote(t))
	time.Sleep(20 * time.Second)
	if n := c.Pings(); n != 0 {
		t.Fatalf("server pinged %d times within 20s; default keepalive is 25s", n)
	}
	waitFor(t, 10*time.Second, "the first default-interval server ping", func() bool { return c.Pings() >= 1 })
}

// The fast counterpart on the client: --keepalive 200ms pings repeatedly.
//
// conformance:tags viable
func TestClientSendsKeepalivePings(t *testing.T) {
	fake := harness.StartFakeServer(t)
	harness.StartClient(t, fake.Server().Via("--keepalive", "200ms"), fmt.Sprintf("127.0.0.1:%d:127.0.0.1:9", harness.FreePort(t)))
	waitFor(t, 5*time.Second, "3 pings from the client", func() bool { return fake.Pings() >= 3 })
}

// --keepalive 0s disables client pings.
//
// conformance:tags viable
func TestClientKeepaliveZeroSendsNoPings(t *testing.T) {
	fake := harness.StartFakeServer(t)
	harness.StartClient(t, fake.Server().Via("--keepalive", "0s"), fmt.Sprintf("127.0.0.1:%d:127.0.0.1:9", harness.FreePort(t)))
	time.Sleep(1500 * time.Millisecond) // absence of a timer-driven event
	if n := fake.Pings(); n != 0 {
		t.Fatalf("client sent %d pings with --keepalive 0s", n)
	}
}
