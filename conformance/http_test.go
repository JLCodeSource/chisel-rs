package conformance_test

import (
	"bufio"
	"fmt"
	"net"
	"net/http"
	"regexp"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	"github.com/jpillora/chisel/conformance/harness"
)

func httpURL(srv *harness.Server, path string) string { return "http://" + srv.Addr() + path }

// B-123
// conformance:tags viable
func TestHealthEndpoint(t *testing.T) {
	srv := harness.StartServer(t)
	r := harness.Get(t, httpURL(srv, "/health"))
	if r.Status != 200 || r.Body != "OK\n" {
		t.Fatalf("want 200 \"OK\\n\", got %+v", r)
	}
}

// B-124
// conformance:tags viable
func TestVersionEndpointMatchesCLIVersion(t *testing.T) {
	srv := harness.StartServer(t)
	want := strings.TrimSuffix(run(t, harness.ServerBin(t), "--version").Stdout, "\n")
	r := harness.Get(t, httpURL(srv, "/version"))
	if r.Status != 200 || r.Body != want {
		t.Fatalf("want 200 %q (no newline), got %+v", want, r)
	}
}

// B-125
// conformance:tags viable
func TestUnknownPathIsNotFound(t *testing.T) {
	srv := harness.StartServer(t)
	for _, path := range []string{"/", "/nope", "/health/", "/version/x"} {
		t.Run(path, func(t *testing.T) {
			r := harness.Get(t, httpURL(srv, path))
			if r.Status != 404 || r.Body != "Not found" {
				t.Fatalf("want 404 \"Not found\", got %+v", r)
			}
		})
	}
}

func upgradeRequest(t *testing.T, target, protocol string) *http.Request {
	t.Helper()
	req, err := http.NewRequest(http.MethodGet, target, nil)
	if err != nil {
		t.Fatal(err)
	}
	req.Header.Set("Connection", "Upgrade")
	req.Header.Set("Upgrade", "websocket")
	req.Header.Set("Sec-WebSocket-Version", "13")
	req.Header.Set("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")
	req.Header.Set("Sec-WebSocket-Protocol", protocol)
	return req
}

// B-121 (a websocket upgrade with another subprotocol is treated as a normal HTTP request)
// conformance:tags parity
func TestOtherSubprotocolFallsThroughToRoutes(t *testing.T) {
	srv := harness.StartServer(t)
	r := harness.Do(t, upgradeRequest(t, httpURL(srv, "/health"), "other"))
	if r.Status != 200 || r.Body != "OK\n" {
		t.Fatalf("want /health to answer 200 \"OK\\n\", got %+v", r)
	}
	r = harness.Do(t, upgradeRequest(t, httpURL(srv, "/nope"), "other"))
	if r.Status != 404 {
		t.Fatalf("want 404, got %+v", r)
	}
}

// B-121 (log line)
// conformance:tags parity
func TestOtherSubprotocolIsLogged(t *testing.T) {
	srv := harness.StartServer(t)
	harness.Do(t, upgradeRequest(t, httpURL(srv, "/health"), "other"))
	srv.WaitLog(t, "server: ignored client connection using protocol 'other', expected 'chisel-v3'", 5*time.Second)
}

// B-126
// conformance:tags viable
func TestWebSocketOriginIsNotChecked(t *testing.T) {
	srv := harness.StartServer(t)
	d := websocket.Dialer{Subprotocols: []string{harness.Subprotocol}, HandshakeTimeout: 5 * time.Second}
	ws, _, err := d.Dial(fmt.Sprintf("ws://%s", srv.Addr()), http.Header{"Origin": {"http://evil.example"}})
	if err != nil {
		t.Fatalf("cross-origin websocket upgrade refused: %v", err)
	}
	ws.Close()
}

// backendServer records what reaches it.
func backendServer(t *testing.T) (addr string, seen chan *http.Request) {
	t.Helper()
	seen = make(chan *http.Request, 8)
	addr = harness.StartHTTP(t, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		seen <- r.Clone(r.Context())
		w.Header().Set("X-Backend", "yes")
		fmt.Fprintf(w, "backend saw %s", r.URL.RequestURI())
	}))
	return addr, seen
}

// B-025 B-122
// conformance:tags viable
func TestBackendProxiesPlainHTTP(t *testing.T) {
	for _, flag := range []string{"--backend", "--proxy"} {
		t.Run(flag, func(t *testing.T) {
			addr, seen := backendServer(t)
			srv := harness.StartServer(t, flag, "http://"+addr)
			r := harness.Get(t, httpURL(srv, "/some/path?x=1"))
			if r.Status != 200 || r.Body != "backend saw /some/path?x=1" || r.Header.Get("X-Backend") != "yes" {
				t.Fatalf("not proxied: %+v", r)
			}
			if got := (<-seen).Host; got != addr {
				t.Fatalf("backend saw Host %q, want %q", got, addr)
			}
		})
	}
}

// B-122 (chisel's own routes are shadowed by the backend)
// conformance:tags viable
func TestBackendShadowsHealthAndVersion(t *testing.T) {
	addr, _ := backendServer(t)
	srv := harness.StartServer(t, "--backend", "http://"+addr)
	for _, path := range []string{"/health", "/version", "/anything"} {
		if r := harness.Get(t, httpURL(srv, path)); r.Body != "backend saw "+path {
			t.Fatalf("%s not proxied: %+v", path, r)
		}
	}
}

// B-025 (tunnels keep working next to a backend)
// conformance:tags viable
func TestBackendDoesNotBreakTunnels(t *testing.T) {
	addr, _ := backendServer(t)
	harness.AssertTunnel(t, harness.StartServer(t, "--backend", "http://"+addr))
}

// B-025 B-142
// conformance:tags parity
func TestBackendLogsReverseProxyEnabled(t *testing.T) {
	addr, _ := backendServer(t)
	srv := harness.StartServer(t, "--backend", "http://"+addr)
	assertContains(t, "server logs", srv.Logs(), "server: Reverse proxy enabled")
}

// B-127: an unreachable backend is answered "502 Bad Gateway" with an empty
// body, and the dial error is logged as Go's httputil.ReverseProxy does
// (defaultErrorHandler: log.Printf("http: proxy error: %v", err), then
// WriteHeader(502)): stamped by the standard logger, with no "server:" prefix.
//
// conformance:tags parity
func TestBackendUnreachableIsBadGatewayAndLogged(t *testing.T) {
	port := harness.FreePort(t)
	srv := harness.StartServer(t, "--backend", fmt.Sprintf("http://127.0.0.1:%d", port))
	r := harness.Get(t, httpURL(srv, "/x"))
	if r.Status != http.StatusBadGateway || r.Body != "" || r.Header.Get("Content-Length") != "0" {
		t.Fatalf("got %d %q (Content-Length %q), want 502 with an empty body",
			r.Status, r.Body, r.Header.Get("Content-Length"))
	}
	line := regexp.MustCompile(`(?m)^\d{4}/\d\d/\d\d \d\d:\d\d:\d\d http: proxy error: ` +
		regexp.QuoteMeta(refusedDial(t, port)) + `$`)
	waitFor(t, 5*time.Second, "proxy error line", func() bool { return line.MatchString(srv.Logs()) })
}

// B-127: a backend that accepts and reads the request, then hangs up before
// answering, is a transport error before the response head, which Go's
// httputil.ReverseProxy handles like a failed dial: "http: proxy error: <err>"
// on the standard logger and a 502 with an empty body. A reset (SO_LINGER 0)
// is logged as the read error, naming both ends, in the platform's wording
// (resetRead); a clean close as "EOF".
//
// conformance:tags parity
func TestBackendHangupBeforeAnswerIsBadGatewayAndLogged(t *testing.T) {
	for _, tc := range []struct {
		name   string
		hangup func(net.Conn)
		err    func(backend string) string // the logged error, as a regexp
	}{
		{"reset", harness.Reset, func(backend string) string {
			return `read tcp 127\.0\.0\.1:\d+->` + regexp.QuoteMeta(backend) + `: ` + regexp.QuoteMeta(resetRead(t))
		}},
		{"close", func(c net.Conn) { c.Close() }, func(string) string { return `EOF` }},
	} {
		t.Run(tc.name, func(t *testing.T) {
			addr := harness.StartTCP(t, func(c net.Conn) {
				http.ReadRequest(bufio.NewReader(c))
				tc.hangup(c)
			})
			srv := harness.StartServer(t, "--backend", "http://"+addr)
			r := harness.Get(t, httpURL(srv, "/x"))
			if r.Status != http.StatusBadGateway || r.Body != "" || r.Header.Get("Content-Length") != "0" {
				t.Fatalf("got %d %q (Content-Length %q), want 502 with an empty body",
					r.Status, r.Body, r.Header.Get("Content-Length"))
			}
			line := regexp.MustCompile(`(?m)^\d{4}/\d\d/\d\d \d\d:\d\d:\d\d http: proxy error: ` + tc.err(addr) + `$`)
			waitFor(t, 5*time.Second, "proxy error line", func() bool { return line.MatchString(srv.Logs()) })
		})
	}
}

// B-025
// conformance:tags viable
func TestBackendWithoutHostIsFatal(t *testing.T) {
	p := serverProc(t, nil, "--port", fmt.Sprint(harness.FreePort(t)), "--backend", "nohost")
	if code := p.WaitExit(t, 10*time.Second); code != 1 {
		t.Fatalf("exit %d, want 1:\n%s", code, p.Logs())
	}
	assertContains(t, "logs", p.Logs(), "server: Missing protocol (nohost)")
}
