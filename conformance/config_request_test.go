package conformance_test

import (
	"regexp"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// B-184: the server's first SSH request must be a valid "config"
// (server/server_handler.go:101-113). Anything else gets a failure reply
// carrying the server's error text. At debug the server logs
// "session#N: Verifying configuration" once the SSH handshake is done, before
// any request arrives, then "session#N: Failed: <that text>".

// conformance:tags parity
func TestServerRejectsNonConfigFirstRequest(t *testing.T) {
	assertConfigRefused(t, "ping", nil, "server: expecting config request")
}

// conformance:tags parity
func TestServerRejectsInvalidConfigPayload(t *testing.T) {
	assertConfigRefused(t, "config", []byte("not json"), "server: invalid config")
}

// assertConfigRefused sends the server (run with -v) a first request of type
// typ with payload, and fails unless it is refused with reply want and the
// two debug lines above, in order.
func assertConfigRefused(t *testing.T, typ string, payload []byte, want string) {
	t.Helper()
	srv := harness.StartServer(t, "-v")
	sc := harness.DialSSH(t, srv.Port, "", "")
	defer sc.Close()
	ok, reply, err := sc.SendRequest(typ, true, payload)
	if err != nil {
		t.Fatalf("%s request: %v", typ, err)
	}
	if ok || string(reply) != want {
		t.Fatalf("%s request: accepted=%v reply %q, want refused with %q", typ, ok, reply, want)
	}
	const ts = `\d{4}/\d\d/\d\d \d\d:\d\d:\d\d `
	lines := regexp.MustCompile(`(?m)^` + ts + `server: session#(\d+): Verifying configuration\n` +
		ts + `server: session#(\d+): Failed: ` + regexp.QuoteMeta(want) + `$`)
	waitFor(t, 5*time.Second, "Verifying/Failed debug lines", func() bool {
		m := lines.FindStringSubmatch(srv.Logs())
		return m != nil && m[1] == m[2]
	})
}
