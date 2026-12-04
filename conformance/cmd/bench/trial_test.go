package main

import (
	"errors"
	"testing"
	"time"
)

// fakeClock is virtual time for the readiness poll: sleep advances it, and the
// fake dial succeeds once it reaches ready. No real time passes.
type fakeClock struct {
	t, ready time.Duration
	dials    int
}

func (c *fakeClock) poller() poller {
	epoch := time.Unix(0, 0)
	return poller{
		now:   func() time.Time { return epoch.Add(c.t) },
		sleep: func(d time.Duration) { c.t += d },
		dial: func(string) error {
			c.dials++
			if c.t < c.ready {
				return errors.New("connection refused")
			}
			return nil
		},
	}
}

// connect_ms compares combos whose gaps are about 0.5 ms (crs-16c), so the poll
// must notice readiness well inside that: within 250 µs of the moment the port
// starts accepting, wherever that moment falls between two polls.
func TestWaitDialSeesReadinessWithin250us(t *testing.T) {
	for _, ready := range []time.Duration{
		0, 50 * time.Microsecond, 1100 * time.Microsecond, 2700 * time.Microsecond, 5500 * time.Microsecond,
	} {
		c := &fakeClock{ready: ready}
		if err := c.poller().waitDial("127.0.0.1:1", 10*time.Second, nil); err != nil {
			t.Fatalf("ready at %s: %v", ready, err)
		}
		if late := c.t - ready; late > 250*time.Microsecond {
			t.Errorf("ready at %s, seen at %s: %s late (poll every %s)", ready, c.t, late, pollInterval)
		}
	}
}

// The poll gives up after within, and reports a process that exited.
func TestWaitDialTimesOutAndNoticesExit(t *testing.T) {
	c := &fakeClock{ready: time.Hour}
	if err := c.poller().waitDial("127.0.0.1:1", 10*time.Millisecond, nil); err == nil {
		t.Fatal("want a timeout")
	}
	dead := make(chan struct{})
	close(dead)
	c = &fakeClock{ready: time.Hour}
	if err := c.poller().waitDial("127.0.0.1:1", time.Second, dead); err == nil || c.dials != 0 {
		t.Fatalf("err = %v after %d dials, want an exit error before dialling", err, c.dials)
	}
}

// tunnel_ready_ms ends only when a request has round-tripped through the
// tunnel: a local port that accepts while the SSH session is still coming up
// (crs-q9y) must not count. The probe is retried until it succeeds, and the
// wait notices it within 250 µs, gives up after within and reports an exit.
func TestWaitTunnelNeedsARoundTrip(t *testing.T) {
	for _, ready := range []time.Duration{0, 3 * time.Millisecond, 40 * time.Millisecond} {
		c := &fakeClock{ready: ready}
		p := c.poller()
		probe := func() error {
			if c.t < c.ready {
				return errors.New("EOF: the tunnel is not up yet")
			}
			return nil
		}
		if err := p.waitTunnel(probe, 10*time.Second, nil); err != nil {
			t.Fatalf("ready at %s: %v", ready, err)
		}
		if late := c.t - ready; late > 250*time.Microsecond {
			t.Errorf("ready at %s, seen at %s: %s late", ready, c.t, late)
		}
		if c.dials != 0 {
			t.Errorf("ready at %s: waitTunnel dialled %d times; only a round trip counts", ready, c.dials)
		}
	}
	c := &fakeClock{ready: time.Hour}
	never := func() error { return errors.New("EOF") }
	if err := c.poller().waitTunnel(never, 10*time.Millisecond, nil); err == nil {
		t.Fatal("want a timeout")
	}
	dead := make(chan struct{})
	close(dead)
	probes := 0
	if err := c.poller().waitTunnel(func() error { probes++; return nil }, time.Second, dead); err == nil || probes != 0 {
		t.Fatalf("err = %v after %d probes, want an exit error before probing", err, probes)
	}
}

// tunnel_ready_ms is reported right after connect_ms, which stays for continuity.
func TestMetricsReportTunnelReadyAfterConnect(t *testing.T) {
	defs := Metrics(DefaultConfig())
	if len(defs) < 2 || defs[0].Name != "connect_ms" || defs[1].Name != "tunnel_ready_ms" {
		t.Fatalf("first metrics = %+v, want connect_ms then tunnel_ready_ms", defs[:2])
	}
	if defs[1].Unit != "ms" || defs[1].HigherBetter {
		t.Errorf("tunnel_ready_ms = %+v, want ms, lower is better", defs[1])
	}
}
