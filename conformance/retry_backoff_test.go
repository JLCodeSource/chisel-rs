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

// startRetryClient starts a client against srv with a free-port tunnel to echo
// and the given extra client flags.
func startRetryClient(t *testing.T, srv *harness.Server, echo string, flags ...string) *harness.Proc {
	t.Helper()
	return harness.StartClient(t, srv.Via(flags...), fmt.Sprintf("127.0.0.1:%d:%s", harness.FreePort(t), echo))
}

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
	client := startRetryClient(t, srv, echo, "--min-retry-interval", "100ms", "--max-retry-interval", "400ms")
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
	client := startRetryClient(t, srv, echo, "--min-retry-interval", "200ms", "--max-retry-interval", "50ms")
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
	client := startRetryClient(t, srv, echo, "--max-retry-count", "3", "--min-retry-interval", "50ms", "--max-retry-interval", "100ms")
	srv.Stop()
	client.WaitExit(t, 15*time.Second)
	assertContains(t, "client logs", client.Logs(), "(Attempt: 1/3)", "(Attempt: 2/3)", "Give up")
}

// After a connection that lasted over 5s the backoff resets: the first retry
// after the next drop is --min-retry-interval again, not the grown delay.
// (Timer-driven: the 5s stability threshold is part of the behaviour.) The
// outages are a proxy in front of the server going down and up, not a server
// restart: a restart frees the server's port for the length of the backoff, and
// on a busy machine anything that binds it meanwhile kills the restarted server
// (crs-ifh).
//
// conformance:tags viable
func TestClientBackoffResetsAfterStableSession(t *testing.T) {
	srv := harness.StartServer(t)
	echo := harness.StartEcho(t)
	proxy := harness.StartResetProxy(t, srv.Addr())
	via := srv.Through(proxy.Port)
	client := startRetryClient(t, via, echo, "--min-retry-interval", "100ms", "--max-retry-interval", "1s")
	// grow the backoff while the server is unreachable
	proxy.Down()
	client.WaitLogCount(t, "Retrying in", 4, 15*time.Second)
	proxy.Up()
	client.WaitLogCount(t, "Connected", 2, 15*time.Second)
	grown := len(retryDelays(t, client.Logs()))
	// a stable session: longer than the 5s threshold
	time.Sleep(6 * time.Second)
	proxy.Down()
	client.WaitLogCount(t, "Retrying in", grown+1, 10*time.Second)
	ds := retryDelays(t, client.Logs())
	if got := ds[grown]; got != 100*time.Millisecond {
		t.Fatalf("first retry after a stable session was %s, want 100ms (all: %v)", got, ds)
	}
}

// The logged delays are really waited: the gaps between consecutive
// "Retrying in" lines add up to the announced delays (the attempt in between is
// an instant refusal, so not much more), and every delay lies inside the
// --min/--max window. The bounds allow for the harness reading lines late on a
// loaded machine (see the comment in the test).
//
// conformance:tags viable
func TestClientBackoffDelaysAreActuallyWaited(t *testing.T) {
	const min, max = 500 * time.Millisecond, 2 * time.Second
	srv := harness.StartServer(t)
	echo := harness.StartEcho(t)
	client := startRetryClient(t, srv, echo, "--min-retry-interval", min.String(), "--max-retry-interval", max.String())
	srv.Stop()
	client.WaitLogCount(t, "Retrying in", 6, 60*time.Second)
	ds := retryDelays(t, client.Logs())[:6]
	at := client.LogTimes("Retrying in")[:6]
	// The harness stamps a line when it reads it, so a measured gap is the client's real wait
	// plus the read lag of line i minus that of line i-1. On a loaded machine a late read of
	// line i-1 shortens the next gap by that lag (crs-79a). So each gap is held only to half
	// its delay, which a client that does not wait cannot reach (a refused dial is instant),
	// and the total over all gaps, where the lags cancel except the first line's and the
	// last's, to the logged sum within 500 ms.
	var waited, logged time.Duration
	for i, d := range ds {
		if d < min || d > max {
			t.Fatalf("delay %d (%s) outside [%s, %s]; all: %v", i, d, min, max, ds)
		}
		if i == 0 {
			continue
		}
		gap, want := at[i].Sub(at[i-1]), ds[i-1]
		if gap < want/2 || gap > want+3*time.Second {
			t.Fatalf("gap before retry %d was %s, want about %s (delays %v)", i, gap, want, ds)
		}
		waited += gap
		logged += want
	}
	if waited < logged-500*time.Millisecond {
		t.Fatalf("retries waited %s in total, want about %s (delays %v)", waited, logged, ds)
	}
}

// A connection that ends before the 5s stability threshold does NOT reset the
// backoff: the next retry continues the doubling instead of starting at min.
// The outages are the reset proxy going down, as in
// TestClientBackoffResetsAfterStableSession (crs-53e).
//
// conformance:tags viable
func TestClientBackoffKeepsGrowingAfterShortSession(t *testing.T) {
	const min, max = 100 * time.Millisecond, 3 * time.Second
	srv := harness.StartServer(t)
	echo := harness.StartEcho(t)
	proxy := harness.StartResetProxy(t, srv.Addr())
	client := startRetryClient(t, srv.Through(proxy.Port), echo, "--min-retry-interval", min.String(), "--max-retry-interval", max.String())
	proxy.Down()
	client.WaitLogCount(t, "Retrying in", 3, 15*time.Second)
	proxy.Up()
	client.WaitLogCount(t, "Connected", 2, 15*time.Second)
	grown := len(retryDelays(t, client.Logs()))
	// drop the session well inside the 5s threshold
	proxy.Down()
	client.WaitLogCount(t, "Retrying in", grown+1, 10*time.Second)
	ds := retryDelays(t, client.Logs())
	want := min << grown
	if want > max {
		want = max
	}
	if got := ds[grown]; got != want {
		t.Fatalf("first retry after a short session was %s, want %s (all: %v)", got, want, ds)
	}
}

// With --max-retry-count the attempt counter also restarts after a stable
// session: a client that was one attempt from giving up gets a fresh budget.
// (Timer-driven: the 5s stability threshold is part of the behaviour.) The
// outages are the reset proxy going down (crs-53e).
//
// conformance:tags viable
func TestClientRetryCountResetsAfterStableSession(t *testing.T) {
	srv := harness.StartServer(t)
	echo := harness.StartEcho(t)
	proxy := harness.StartResetProxy(t, srv.Addr())
	client := startRetryClient(t, srv.Through(proxy.Port), echo, "--max-retry-count", "3", "--min-retry-interval", "1s", "--max-retry-interval", "3s")
	proxy.Down()
	client.WaitLog(t, "(Attempt: 2/3)", 15*time.Second) // one failed attempt from giving up
	proxy.Up()
	client.WaitLogCount(t, "Connected", 2, 15*time.Second)
	time.Sleep(6 * time.Second) // stable session
	proxy.Down()
	// without a reset the very next failure would be attempt 3 and give up
	client.WaitLogCount(t, "(Attempt: 1/3)", 2, 15*time.Second)
	if strings.Contains(client.Logs(), "Give up") {
		t.Fatalf("client gave up although its attempt counter should have reset:\n%s", client.Logs())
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
func waitFor(t testing.TB, timeout time.Duration, what string, cond func() bool) {
	t.Helper()
	if !pollFor(timeout, cond) {
		t.Fatalf("timed out after %s waiting for %s", timeout, what)
	}
}

// pollFor reports whether cond became true within timeout, checking every 50ms.
func pollFor(timeout time.Duration, cond func() bool) bool {
	deadline := time.Now().Add(timeout)
	for !cond() {
		if time.Now().After(deadline) {
			return false
		}
		time.Sleep(50 * time.Millisecond)
	}
	return true
}

// Without --min-retry-interval the first retry waits 1s and the delay doubles
// (B-046 default).
//
// conformance:tags viable
func TestClientDefaultMinRetryIntervalIsOneSecond(t *testing.T) {
	srv := harness.StartServer(t)
	echo := harness.StartEcho(t)
	client := startRetryClient(t, srv, echo)
	srv.Stop()
	client.WaitLogCount(t, "Retrying in", 2, 15*time.Second)
	ds := retryDelays(t, client.Logs())
	if ds[0] != time.Second || ds[1] != 2*time.Second {
		t.Fatalf("default retry delays %v, want 1s then 2s", ds)
	}
}

// Without --max-retry-interval the cap is 5m (B-046 default). Observed without
// waiting: a --min-retry-interval above it is clamped to the min and logs the
// default max it replaced.
//
// conformance:tags parity
func TestClientDefaultMaxRetryIntervalIsFiveMinutes(t *testing.T) {
	_, out := failingClient(t, "--min-retry-interval", "10m", "127.0.0.1:1", idleRemote(t))
	assertContains(t, "client logs", out, "client: max-retry-interval (5m0s) raised to min-retry-interval (10m0s)")
}
