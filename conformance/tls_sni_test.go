package conformance_test

import (
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// Client --sni / --hostname against a real TLS server whose certificate only
// names sni.example.test (main.go:340-348: --hostname sets the Host header and
// the TLS ServerName, --sni then overrides the ServerName). The server is
// dialled as 127.0.0.1, which the certificate does not cover, so verification
// only succeeds when the client presents the certificate's name. The raw
// ServerName/Host values are covered by TestClientHostnameAndSNIOverrides.

const sniName = "sni.example.test"

func sniServer(t *testing.T) (srv *harness.Server, cert string) {
	t.Helper()
	cert, key := harness.NewServerCert(t, sniName)
	return harness.StartServer(t, "--tls-key", key, "--tls-cert", cert).At("https://127.0.0.1"), cert
}

// Without an override the verified name is the dialled host (127.0.0.1),
// which the certificate lacks.
// conformance:tags viable
func TestTLSCARejectsCertNotCoveringDialledHost(t *testing.T) {
	srv, cert := sniServer(t)
	assertTLSRejected(t, srv.Via("--tls-ca", cert))
}

// conformance:tags viable
func TestTLSSNIOverrideVerifiesAgainstCA(t *testing.T) {
	srv, cert := sniServer(t)
	assertTLSTunnel(t, srv.Via("--tls-ca", cert, "--sni", sniName))
}

// --hostname also becomes the TLS ServerName (main.go:343-344).
// conformance:tags viable
func TestTLSHostnameVerifiesAgainstCA(t *testing.T) {
	srv, cert := sniServer(t)
	assertTLSTunnel(t, srv.Via("--tls-ca", cert, "--hostname", sniName))
}

// --sni wins over --hostname for the ServerName (main.go:346-348), so a
// matching --sni rescues a --hostname the certificate does not cover, and the
// reverse fails.
// conformance:tags viable
func TestTLSSNIWinsOverHostname(t *testing.T) {
	srv, cert := sniServer(t)
	assertTLSTunnel(t, srv.Via("--tls-ca", cert, "--hostname", "other.example.test", "--sni", sniName))
}

// conformance:tags viable
func TestTLSWrongSNIRejected(t *testing.T) {
	srv, cert := sniServer(t)
	assertTLSRejected(t, srv.Via("--tls-ca", cert, "--hostname", sniName, "--sni", "other.example.test"))
}

// --tls-skip-verify accepts any name, so an unrelated --sni still tunnels.
// conformance:tags viable
func TestTLSSkipVerifyIgnoresSNIMismatch(t *testing.T) {
	srv, _ := sniServer(t)
	assertTLSTunnel(t, srv.Via("--tls-skip-verify", "--sni", "other.example.test"))
}

// Server --tls-domain together with key and cert (server/server_listen.go:
// 26-29) is a startup error, exit 1, before any listener or LetsEncrypt work.
// conformance:tags viable
func TestTLSDomainWithKeyCertIsFatal(t *testing.T) {
	c := harness.NewTLSCerts(t)
	p := harness.SpawnServer(t, "--port", fmt.Sprint(harness.FreePort(t)),
		"--tls-domain", "example.test", "--tls-key", c.ServerKey, "--tls-cert", c.ServerCert)
	assertFatal(t, p, "cannot use key/cert and domains")
	if code := p.WaitExit(t, 10*time.Second); code != 1 {
		t.Fatalf("exit code %d, want 1", code)
	}
	if strings.Contains(p.Logs(), "Listening on") {
		t.Fatalf("server listened despite the conflict:\n%s", p.Logs())
	}
}

// Only one of key/cert does not make "key and cert", so --tls-domain is not
// rejected (it is the half-config case, B-081); the server proceeds to
// LetsEncrypt. Not tested here (needs the network).
