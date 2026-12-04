package conformance_test

import (
	"fmt"
	"io"
	"net/http"
	"regexp"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// requestLine matches one line of jpillora/requestlog's default format, as the
// Go server prints it under -v (server/server.go:175-179, TrustProxy): a
// millisecond timestamp, method, path (no query), status, the duration with
// its fraction cut off (fmtDuration), then the body size when there is one
// (sizestr) and the client IP when it is not localhost. No colours: stdout is
// not a terminal here.
func requestLine(method, path string, code int, tail string) *regexp.Regexp {
	return regexp.MustCompile(fmt.Sprintf(
		`(?m)^\d{4}/\d\d/\d\d \d\d:\d\d:\d\d\.\d{3} %s %s %d [0-9a-zµ]+%s$`,
		regexp.QuoteMeta(method), regexp.QuoteMeta(path), code, tail))
}

func waitForLine(t *testing.T, p *harness.Proc, re *regexp.Regexp) {
	t.Helper()
	waitFor(t, 5*time.Second, "request line "+re.String(), func() bool {
		return re.MatchString(p.Logs())
	})
}

func send(t *testing.T, method, url string, header map[string]string) {
	t.Helper()
	req, err := http.NewRequest(method, url, nil)
	if err != nil {
		t.Fatal(err)
	}
	for k, v := range header {
		req.Header.Set(k, v)
	}
	harness.Do(t, req)
}

// B-030: with -v every plain HTTP request is logged on its own line once it
// has been answered: /health, /version, 404s, other methods, and the query
// string left out of the path.
//
// conformance:tags parity
func TestServerVerboseLogsHTTPRequests(t *testing.T) {
	srv := harness.StartServer(t, "-v")
	base := fmt.Sprintf("http://127.0.0.1:%d", srv.Port)
	for _, c := range []struct {
		method, path string
		code         int
		tail         string
	}{
		{"GET", "/health", 200, ` 3B`},
		{"GET", "/version", 200, ` \d+B`},
		{"GET", "/nope", 404, ` 9B`},
		{"POST", "/health?x=1", 200, ` 3B`},
	} {
		t.Run(c.method+" "+c.path, func(t *testing.T) {
			send(t, c.method, base+c.path, nil)
			path := regexp.MustCompile(`\?.*`).ReplaceAllString(c.path, "")
			waitForLine(t, srv.Proc, requestLine(c.method, path, c.code, c.tail))
		})
	}
}

// B-030: the client IP comes from X-Forwarded-For (its first public address)
// or X-Real-Ip (tomasen/realip, TrustProxy); localhost is never shown.
//
// conformance:tags parity
func TestServerVerboseLogsTheForwardedClientIP(t *testing.T) {
	srv := harness.StartServer(t, "-v")
	url := fmt.Sprintf("http://127.0.0.1:%d/version", srv.Port)
	send(t, "GET", url, map[string]string{"X-Forwarded-For": "10.1.2.3, 203.0.113.7"})
	waitForLine(t, srv.Proc, requestLine("GET", "/version", 200, ` \d+B \(203\.0\.113\.7\)`))
	send(t, "GET", url, map[string]string{"X-Real-Ip": "198.51.100.9"})
	waitForLine(t, srv.Proc, requestLine("GET", "/version", 200, ` \d+B \(198\.51\.100\.9\)`))
}

// B-030: requests passed to --backend are logged with the backend's status and
// the size of the body it sent.
//
// conformance:tags parity
func TestServerVerboseLogsBackendRequests(t *testing.T) {
	backend := harness.StartHTTP(t, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/x" {
			http.NotFound(w, r)
			return
		}
		io.WriteString(w, "hello")
	}))
	srv := harness.StartServer(t, "-v", "--backend", "http://"+backend)
	base := fmt.Sprintf("http://127.0.0.1:%d", srv.Port)
	send(t, "GET", base+"/x", nil)
	waitForLine(t, srv.Proc, requestLine("GET", "/x", 200, ` 5B`))
	send(t, "GET", base+"/missing", nil)
	waitForLine(t, srv.Proc, requestLine("GET", "/missing", 404, ` 19B`))
}

// B-030 B-127: an unreachable backend's 502 is logged too, with no size (the
// proxy's error handler writes no body).
//
// conformance:tags parity
func TestServerVerboseLogsBadGateway(t *testing.T) {
	srv := harness.StartServer(t, "-v", "--backend", fmt.Sprintf("http://127.0.0.1:%d", harness.FreePort(t)))
	send(t, "GET", fmt.Sprintf("http://127.0.0.1:%d/x", srv.Port), nil)
	waitForLine(t, srv.Proc, requestLine("GET", "/x", 502, ``))
}

// B-030: a refused websocket upgrade is logged with its status and body size
// (gorilla's http.Error text), and a chisel session as "GET / 200" with no
// size once it ends (a hijacked connection never calls WriteHeader).
//
// conformance:tags parity
func TestServerVerboseLogsUpgrades(t *testing.T) {
	srv := harness.StartServer(t, "-v")
	url := fmt.Sprintf("http://127.0.0.1:%d/", srv.Port)
	send(t, "GET", url, map[string]string{
		"Upgrade":                "websocket",
		"Connection":             "Upgrade",
		"Sec-WebSocket-Protocol": harness.Subprotocol,
		"Sec-WebSocket-Version":  "13",
	})
	waitForLine(t, srv.Proc, requestLine("GET", "/", 400, ` 12B`))

	client := harness.StartClient(t, srv, idleRemote(t))
	client.Stop()
	waitForLine(t, srv.Proc, requestLine("GET", "/", 200, ``))
}

// B-030: without -v no request is logged.
//
// conformance:tags parity
func TestServerQuietLogsNoHTTPRequests(t *testing.T) {
	srv := harness.StartServer(t)
	url := fmt.Sprintf("http://127.0.0.1:%d/health", srv.Port)
	send(t, "GET", url, nil)
	send(t, "GET", url+"x", nil)
	time.Sleep(300 * time.Millisecond) // the line would follow the response at once
	if re := requestLine("GET", "/health", 200, ` 3B`); re.MatchString(srv.Logs()) {
		t.Fatalf("request logged without -v:\n%s", srv.Logs())
	}
}
