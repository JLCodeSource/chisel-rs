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
