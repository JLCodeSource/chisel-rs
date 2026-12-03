package conformance_test

import (
	"crypto/tls"
	"fmt"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// failingClient runs a one-shot client (no retries) and returns its result and combined output.
func failingClient(t *testing.T, args ...string) (harness.Result, string) {
	t.Helper()
	r := harness.RunClient(t, args...)
	return r, r.Stdout + r.Stderr
}

// B-029 (client side)
// conformance:tags parity
func TestClientPidFile(t *testing.T) {
	srv := harness.StartServer(t)
	dir := t.TempDir()
	p := harness.Spawn(t, harness.Cmd{
		Bin:  harness.ClientBin(t),
		Args: []string{"client", "--pid", srv.Addr(), idleRemote(t)},
		Dir:  dir,
	})
	p.WaitLog(t, "Connected", 10*time.Second)
	assertPidFile(t, dir, p.Pid())
}

// B-041
// conformance:tags parity
func TestClientConnectingLogNormalisesServerURL(t *testing.T) {
	port := harness.FreePort(t)
	hostPort := fmt.Sprintf("127.0.0.1:%d", port)
	cases := map[string]string{
		hostPort:             "client: Connecting to ws://" + hostPort,
		"http://" + hostPort: "client: Connecting to ws://" + hostPort,
		"http://127.0.0.1":   "client: Connecting to ws://127.0.0.1:80",
		"https://127.0.0.1":  "client: Connecting to wss://127.0.0.1:443",
	}
	for in, want := range cases {
		t.Run(in, func(t *testing.T) {
			_, out := failingClient(t, in, idleRemote(t))
			assertContains(t, "client logs", out, want)
		})
	}
}

// B-041 (" via <proxy>" suffix)
// conformance:tags parity
func TestClientConnectingLogViaProxy(t *testing.T) {
	px := harness.StartConnectProxy(t)
	srv := harness.StartServer(t)
	c := harness.StartClient(t, srv.Via("--proxy", "http://"+px.Addr), idleRemote(t))
	assertContains(t, "client logs", c.Logs(), fmt.Sprintf("client: Connecting to ws://127.0.0.1:%d via http://%s", srv.Port, px.Addr))
}

// B-042
// conformance:tags viable
func TestClientInvalidAuthStringIsFatal(t *testing.T) {
	srv := harness.StartServer(t)
	r, out := failingClient(t, "--auth", "nocolon", srv.Addr(), idleRemote(t))
	if r.Code == 0 {
		t.Fatalf("want failure:\n%s", out)
	}
	assertContains(t, "client logs", out, "invalid auth string, expected <user>:<pass>")
}

// B-044
// conformance:tags viable
func TestClientKeepaliveNeedsUnit(t *testing.T) {
	srv := harness.StartServer(t)
	if r, out := failingClient(t, "--keepalive", "5", srv.Addr(), idleRemote(t)); r.Code == 0 {
		t.Fatalf("--keepalive 5 (no unit) must fail:\n%s", out)
	}
	for _, v := range []string{"0s", "5s", "1m"} {
		harness.AssertTunnel(t, srv.Via("--keepalive", v))
	}
}

// B-046
// conformance:tags parity
func TestClientRetryIntervalClampLogged(t *testing.T) {
	_, out := failingClient(t, "--min-retry-interval", "5s", "--max-retry-interval", "1s", "127.0.0.1:1", idleRemote(t))
	assertContains(t, "client logs", out, "client: max-retry-interval (1s) raised to min-retry-interval (5s)")
}

// B-047
// conformance:tags viable
func TestClientInvalidProxyURLIsFatal(t *testing.T) {
	r, out := failingClient(t, "--proxy", "http://%zz", "127.0.0.1:1", idleRemote(t))
	if r.Code == 0 {
		t.Fatalf("want failure:\n%s", out)
	}
	assertContains(t, "client logs", out, "Invalid proxy URL")
}

// B-047
// conformance:tags viable
func TestClientUnsupportedSocksProxySchemeFails(t *testing.T) {
	r, out := failingClient(t, "--proxy", "socks4://127.0.0.1:1", "127.0.0.1:1", idleRemote(t))
	if r.Code == 0 {
		t.Fatalf("want failure:\n%s", out)
	}
	assertContains(t, "client logs", out, "unsupported socks proxy type")
}

// B-047: gorilla/websocket only knows http:// and socks5:// proxies, so
// https:// (TLS to the proxy) is not supported by Go either: the connection
// fails with "proxy: unknown scheme: https" (client.go setProxy -> gorilla
// proxy_FromURL, x_net_proxy.go:237).
// conformance:tags viable
func TestClientHTTPSProxySchemeIsUnknown(t *testing.T) {
	srv := harness.StartServer(t)
	r, out := failingClient(t, "--proxy", "https://127.0.0.1:1", srv.Addr(), idleRemote(t))
	if r.Code == 0 {
		t.Fatalf("want failure:\n%s", out)
	}
	assertContains(t, "client logs", out, "proxy: unknown scheme: https")
}

// B-047 (credentials in the proxy URL)
// conformance:tags viable
func TestViaHTTPConnectProxyWithCredentials(t *testing.T) {
	srv := harness.StartServer(t)
	px := harness.StartConnectProxyAuth(t, "pu", "pp")
	harness.AssertTunnel(t, srv.Via("--proxy", "http://pu:pp@"+px.Addr))
	if px.Count() == 0 {
		t.Fatal("client did not use the CONNECT proxy")
	}
}

// B-047
// conformance:tags viable
func TestViaHTTPConnectProxyWrongCredentialsFails(t *testing.T) {
	srv := harness.StartServer(t)
	px := harness.StartConnectProxyAuth(t, "pu", "pp")
	r, out := failingClient(t, "--proxy", "http://pu:wrong@"+px.Addr, srv.Addr(), idleRemote(t))
	if r.Code == 0 || px.Count() != 0 {
		t.Fatalf("want failure and no tunnel (count=%d):\n%s", px.Count(), out)
	}
}

// B-047
// conformance:tags viable
func TestViaSocks5ProxyWithCredentials(t *testing.T) {
	srv := harness.StartServer(t)
	px := harness.StartSocks5ProxyAuth(t, "su", "sp")
	harness.AssertTunnel(t, srv.Via("--proxy", "socks5://su:sp@"+px.Addr))
	if px.Count() == 0 {
		t.Fatal("client did not use the SOCKS5 proxy")
	}
}

// B-047
// conformance:tags viable
func TestViaSocks5ProxyWrongCredentialsFails(t *testing.T) {
	srv := harness.StartServer(t)
	px := harness.StartSocks5ProxyAuth(t, "su", "sp")
	r, out := failingClient(t, "--proxy", "socks5://su:wrong@"+px.Addr, srv.Addr(), idleRemote(t))
	if r.Code == 0 || px.Count() != 0 {
		t.Fatalf("want failure and no tunnel (count=%d):\n%s", px.Count(), out)
	}
}

// B-047 (socks://, socks5:// and socks5h:// are equivalent)
// conformance:tags viable
func TestViaSocksSchemeAliases(t *testing.T) {
	srv := harness.StartServer(t)
	for _, scheme := range []string{"socks", "socks5", "socks5h"} {
		t.Run(scheme, func(t *testing.T) {
			px := harness.StartSocks5Proxy(t)
			harness.AssertTunnel(t, srv.Via("--proxy", scheme+"://"+px.Addr))
			if px.Count() == 0 {
				t.Fatalf("%s:// did not use the proxy", scheme)
			}
		})
	}
}

// seenRequest is what a fake server observed from the client's upgrade request.
type seenRequest struct {
	Host   string
	Header http.Header
	SNI    string
}

// fakeServer answers every request with 400 and reports what the client sent.
// With tls it serves HTTPS and also records the TLS server name.
func fakeServer(t *testing.T, useTLS bool) (port int, seen chan seenRequest) {
	t.Helper()
	seen = make(chan seenRequest, 8)
	port = harness.FreePort(t)
	var sni string
	srv := &http.Server{Addr: fmt.Sprintf("127.0.0.1:%d", port)}
	srv.Handler = http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		select {
		case seen <- seenRequest{Host: r.Host, Header: r.Header.Clone(), SNI: sni}:
		default:
		}
		http.Error(w, "nope", http.StatusBadRequest)
	})
	if !useTLS {
		go srv.ListenAndServe()
	} else {
		c := harness.NewTLSCerts(t)
		cert, err := tls.LoadX509KeyPair(c.ServerCert, c.ServerKey)
		if err != nil {
			t.Fatal(err)
		}
		srv.TLSConfig = &tls.Config{
			Certificates: []tls.Certificate{cert},
			GetConfigForClient: func(h *tls.ClientHelloInfo) (*tls.Config, error) {
				sni = h.ServerName
				return nil, nil
			},
		}
		go srv.ListenAndServeTLS("", "")
	}
	t.Cleanup(func() { srv.Close() })
	harness.WaitPort(t, srv.Addr, 5*time.Second)
	return port, seen
}

func waitSeen(t *testing.T, seen chan seenRequest) seenRequest {
	t.Helper()
	select {
	case s := <-seen:
		return s
	case <-time.After(10 * time.Second):
		t.Fatal("fake server saw no request")
		return seenRequest{}
	}
}

// B-048
// conformance:tags viable
func TestClientHeadersAreSent(t *testing.T) {
	port, seen := fakeServer(t, false)
	failingClient(t, "--header", "Foo: Bar", "--header", "X-Two:   spaced value  ", fmt.Sprintf("127.0.0.1:%d", port), idleRemote(t))
	got := waitSeen(t, seen)
	if got.Header.Get("Foo") != "Bar" || got.Header.Get("X-Two") != "spaced value" {
		t.Fatalf("headers not sent/trimmed: %v", got.Header)
	}
}

// B-048
// conformance:tags viable
func TestClientInvalidHeaderIsFatal(t *testing.T) {
	r, out := failingClient(t, "--header", "badheader", "127.0.0.1:1", idleRemote(t))
	if r.Code == 0 {
		t.Fatalf("want failure:\n%s", out)
	}
	assertContains(t, "client logs", out, `Invalid header (badheader). Should be in the format "HeaderName: HeaderContent"`)
}

// B-049
// conformance:tags viable
func TestClientHostnameSetsHostHeader(t *testing.T) {
	port, seen := fakeServer(t, false)
	failingClient(t, "--hostname", "front.example.test", fmt.Sprintf("127.0.0.1:%d", port), idleRemote(t))
	if got := waitSeen(t, seen); got.Host != "front.example.test" {
		t.Fatalf("Host = %q, want front.example.test", got.Host)
	}
}

// B-049 (--hostname is also the TLS server name; --sni overrides only that)
// conformance:tags viable
func TestClientHostnameAndSNIOverrides(t *testing.T) {
	cases := []struct {
		name      string
		args      []string
		host, sni string
	}{
		{"hostname", []string{"--hostname", "front.example.test"}, "front.example.test", "front.example.test"},
		{"sni-only", []string{"--sni", "sni.example.test"}, "", "sni.example.test"},
		{"sni-wins", []string{"--hostname", "front.example.test", "--sni", "sni.example.test"}, "front.example.test", "sni.example.test"},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			port, seen := fakeServer(t, true)
			failingClient(t, append(append([]string{"--tls-skip-verify"}, c.args...), fmt.Sprintf("https://127.0.0.1:%d", port), idleRemote(t))...)
			got := waitSeen(t, seen)
			if got.SNI != c.sni {
				t.Errorf("SNI = %q, want %q", got.SNI, c.sni)
			}
			if c.host != "" && got.Host != c.host {
				t.Errorf("Host = %q, want %q", got.Host, c.host)
			}
		})
	}
}

// B-052
// conformance:tags viable
func TestClientRemoteValidation(t *testing.T) {
	srv := harness.StartServer(t)
	addr := srv.Addr()
	cases := map[string]struct {
		remotes []string
		want    string
	}{
		"undecodable": {[]string{"bad:remote:x:y:z"}, "Failed to decode remote 'bad:remote:x:y:z'"},
		"two-stdio":   {[]string{"stdio:1", "stdio:2"}, "Only one stdio is allowed"},
	}
	for name, c := range cases {
		t.Run(name, func(t *testing.T) {
			r, out := failingClient(t, append([]string{addr}, c.remotes...)...)
			if r.Code != 1 {
				t.Fatalf("exit %d, want 1:\n%s", r.Code, out)
			}
			assertContains(t, "client logs", out, c.want)
		})
	}
}

// B-052: Go's net/url accepts a bracketed host only if it is an IPv6 address, so a remote
// with "[abc]" or "[1.2.3.4]" as its host fails to decode (Invalid host).
// conformance:tags viable
func TestClientRejectsABracketedHostThatIsNotIPv6(t *testing.T) {
	srv := harness.StartServer(t)
	for _, host := range []string{"[abc]", "[1.2.3.4]"} {
		remote := fmt.Sprintf("127.0.0.1:%d:%s:%d", harness.FreePort(t), host, harness.FreePort(t))
		t.Run(host, func(t *testing.T) {
			r, out := failingClient(t, srv.Addr(), remote)
			if r.Code != 1 {
				t.Fatalf("exit %d, want 1:\n%s", r.Code, out)
			}
			assertContains(t, "client logs", out, "Failed to decode remote '"+remote+"': Invalid host")
		})
	}
}

// B-052 (two remotes cannot share a local port)
// conformance:tags viable
func TestClientDuplicateLocalPortFails(t *testing.T) {
	srv := harness.StartServer(t)
	port := harness.FreePort(t)
	r, out := failingClient(t, srv.Addr(), fmt.Sprintf("%d:127.0.0.1:1", port), fmt.Sprintf("%d:127.0.0.1:2", port))
	if r.Code == 0 {
		t.Fatalf("want failure:\n%s", out)
	}
	if !strings.Contains(out, "address already in use") && !strings.Contains(out, "cannot listen") {
		t.Fatalf("expected a bind error:\n%s", out)
	}
}
