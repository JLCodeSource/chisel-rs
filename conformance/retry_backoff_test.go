package conformance_test

import (
	"fmt"
	"io"
	"net/http"
	"regexp"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// Behavioural ports of client/client_retry_test.go and the reconnect loop
// (B-046, B-135); the unit-level defaults live in docs/behaviour.md as UNCOVERED.

var retryingRe = regexp.MustCompile(`Retrying in (\S+?)\.\.\.`)

// retryDelays returns the delays logged by "Retrying in <d>..." in order.
func retryDelays(t *testing.T, logs string) []time.Duration {
	t.Helper()
	var ds []time.Duration
	for _, m := range retryingRe.FindAllStringSubmatch(logs, -1) {
		d, err := time.ParseDuration(m[1])
		if err != nil {
			t.Fatalf("bad retry delay %q: %v", m[1], err)
		}
		ds = append(ds, d)
	}
	return ds
}

// While the server stays down the retry delay grows from --min-retry-interval
// (doubling) and is capped at --max-retry-interval.
//
// conformance:tags viable
func TestClientBackoffGrowsAndIsCapped(t *testing.T) {
	srv := harness.StartServer(t)
	echo := harness.StartEcho(t)
	client := harness.StartClient(t, srv.Via("--min-retry-interval", "100ms", "--max-retry-interval", "400ms"),
		fmt.Sprintf("127.0.0.1:%d:%s", harness.FreePort(t), echo))
	srv.Stop()
	client.WaitLogCount(t, "Retrying in", 5, 15*time.Second)
	ds := retryDelays(t, client.Logs())[:5]
	want := []time.Duration{100 * time.Millisecond, 200 * time.Millisecond, 400 * time.Millisecond, 400 * time.Millisecond, 400 * time.Millisecond}
	for i := range want {
		if ds[i] != want[i] {
			t.Fatalf("retry delays %v, want %v", ds, want)
		}
	}
}

// A max below the min is raised to the min, so the delay never grows.
//
// conformance:tags viable
func TestClientBackoffMaxBelowMinIsClamped(t *testing.T) {
	srv := harness.StartServer(t)
	echo := harness.StartEcho(t)
	client := harness.StartClient(t, srv.Via("--min-retry-interval", "200ms", "--max-retry-interval", "50ms"),
		fmt.Sprintf("127.0.0.1:%d:%s", harness.FreePort(t), echo))
	srv.Stop()
	client.WaitLogCount(t, "Retrying in", 3, 15*time.Second)
	for _, d := range retryDelays(t, client.Logs()) {
		if d != 200*time.Millisecond {
			t.Fatalf("retry delays %v, want all 200ms", retryDelays(t, client.Logs()))
		}
	}
}

// Failed connection attempts are logged with their count, "(Attempt: n/max)".
//
// conformance:tags viable
func TestClientLogsAttemptCounts(t *testing.T) {
	srv := harness.StartServer(t)
	echo := harness.StartEcho(t)
	client := harness.StartClient(t, srv.Via("--max-retry-count", "3", "--min-retry-interval", "50ms", "--max-retry-interval", "100ms"),
		fmt.Sprintf("127.0.0.1:%d:%s", harness.FreePort(t), echo))
	srv.Stop()
	client.WaitExit(t, 15*time.Second)
	assertContains(t, "client logs", client.Logs(), "(Attempt: 1/3)", "(Attempt: 2/3)", "Give up")
}

// After a connection that lasted over 5s the backoff resets: the first retry
// after the next drop is --min-retry-interval again, not the grown delay.
// (Timer-driven: the 5s stability threshold is part of the behaviour.)
//
// conformance:tags viable
func TestClientBackoffResetsAfterStableSession(t *testing.T) {
	srv := harness.StartServer(t, "--key", "backoff-reset")
	echo := harness.StartEcho(t)
	local := harness.FreePort(t)
	client := harness.StartClient(t, srv.Via("--min-retry-interval", "100ms", "--max-retry-interval", "1s"),
		fmt.Sprintf("127.0.0.1:%d:%s", local, echo))
	// grow the backoff while the server is down
	srv.Stop()
	client.WaitLogCount(t, "Retrying in", 4, 15*time.Second)
	srv.Restart(t)
	client.WaitLogCount(t, "Connected", 2, 15*time.Second)
	grown := len(retryDelays(t, client.Logs()))
	// a stable session: longer than the 5s threshold
	time.Sleep(6 * time.Second)
	srv.Stop()
	client.WaitLogCount(t, "Retrying in", grown+1, 10*time.Second)
	ds := retryDelays(t, client.Logs())
	if got := ds[grown]; got != 100*time.Millisecond {
		t.Fatalf("first retry after a stable session was %s, want 100ms (all: %v)", got, ds)
	}
}

// waitPostEquals polls POST url with body until the reply equals want.
func waitPostEquals(t *testing.T, url, body, want string, timeout time.Duration) {
	t.Helper()
	c := http.Client{Timeout: 2 * time.Second}
	var last string
	waitFor(t, timeout, fmt.Sprintf("POST %s to reply %q", url, want), func() bool {
		resp, err := c.Post(url, "text/plain", strings.NewReader(body))
		if err != nil {
			last = err.Error()
			return false
		}
		defer resp.Body.Close()
		b, _ := io.ReadAll(resp.Body)
		last = string(b)
		return last == want
	})
}

// waitFor polls cond every 50ms until it holds or the timeout expires.
func waitFor(t *testing.T, timeout time.Duration, what string, cond func() bool) {
	t.Helper()
	deadline := time.Now().Add(timeout)
	for !cond() {
		if time.Now().After(deadline) {
			t.Fatalf("timed out after %s waiting for %s", timeout, what)
		}
		time.Sleep(50 * time.Millisecond)
	}
}
