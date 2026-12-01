package conformance_test

import (
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// Real default keepalive (B-028, B-044), slow lane only. The fast tests in
// keepalive_test.go prove the cadence with a short --keepalive.

// Without --keepalive the client pings every 25s: nothing in the first 20s,
// a ping by ~30s. Observed through a fake server peer.
//
// conformance:tags viable
func TestSlowClientDefaultKeepaliveIs25s(t *testing.T) {
	harness.RequireSlow(t)
	fake := harness.StartFakeServer(t)
	harness.StartClient(t, fake.Server(), idleRemote(t))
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
