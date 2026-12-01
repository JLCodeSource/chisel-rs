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
	assertFirstPingBetween20And30s(t, "client", fake.Pings)
}

// Without --keepalive the server pings an authenticated session every 25s.
//
// conformance:tags viable
func TestSlowServerDefaultKeepaliveIs25s(t *testing.T) {
	harness.RequireSlow(t)
	srv := harness.StartServer(t)
	c := harness.DialSSHPeer(t, srv.Port, "", "", true)
	c.SendConfig(t, idleRemote(t))
	assertFirstPingBetween20And30s(t, "server", c.Pings)
}

// assertFirstPingBetween20And30s pins a 25s default interval: no ping in the
// first 20s, one by 30s (pings counts what the observing peer has received).
func assertFirstPingBetween20And30s(t *testing.T, who string, pings func() int) {
	t.Helper()
	time.Sleep(20 * time.Second)
	if n := pings(); n != 0 {
		t.Fatalf("%s pinged %d times within 20s; default keepalive is 25s", who, n)
	}
	waitFor(t, 10*time.Second, "the first default-interval "+who+" ping", func() bool { return pings() >= 1 })
}
