package conformance_test

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/jpillora/chisel/conformance/harness"
)

// TLS CA coverage for B-083 (server --tls-ca, mutual TLS) and B-084 (client
// --tls-ca replaces the system roots). Complements tls_test.go: the happy
// paths and missing-file cases live there.

// Server log line (server/server_listen.go:103).
// conformance:tags viable
func TestMTLSServerLogsLoadedCAPath(t *testing.T) {
	c := harness.NewTLSCerts(t)
	for name, ca := range map[string]string{"file": c.ClientCert, "dir": c.ClientCertDir} {
		srv := harness.StartServer(t, "--tls-key", c.ServerKey, "--tls-cert", c.ServerCert, "--tls-ca", ca)
		if want := "Loaded CA path: " + ca; !strings.Contains(srv.Logs(), want) {
			t.Fatalf("%s: expected %q in server logs:\n%s", name, want, srv.Logs())
		}
	}
}

// Without --tls-ca the server does not ask for client certificates.
// conformance:tags viable
func TestTLSServerWithoutCAIgnoresClientCert(t *testing.T) {
	c := harness.NewTLSCerts(t)
	srv := tlsServer(t, c)
	assertTLSTunnel(t, srv.Via(c.ClientAuthArgs("--tls-ca", c.ServerCert)...))
}

// A client certificate the server's CA did not sign is rejected (file CA).
// conformance:tags viable
func TestMTLSUntrustedClientCertRejected(t *testing.T) {
	c := harness.NewTLSCerts(t)
	srv := tlsServer(t, c, "--tls-ca", c.ClientCert)
	assertTLSRejected(t, srv.Via("--tls-ca", c.ServerCert,
		"--tls-cert", c.UntrustedClientCert, "--tls-key", c.UntrustedClientKey))
}

// Directory CA (server/server_listen.go:111-121): no client cert is rejected.
// conformance:tags viable
func TestMTLSCADirectoryMissingClientCertRejected(t *testing.T) {
	c := harness.NewTLSCerts(t)
	srv := tlsServer(t, c, "--tls-ca", c.ClientCertDir)
	assertTLSRejected(t, srv.Via("--tls-ca", c.ServerCert))
}

// Directory CA: an untrusted client cert is rejected.
// conformance:tags viable
func TestMTLSCADirectoryUntrustedClientCertRejected(t *testing.T) {
	c := harness.NewTLSCerts(t)
	srv := tlsServer(t, c, "--tls-ca", c.ClientCertDir)
	assertTLSRejected(t, srv.Via("--tls-ca", c.ServerCert,
		"--tls-cert", c.UntrustedClientCert, "--tls-key", c.UntrustedClientKey))
}

// Every file in the CA directory is loaded, so a client cert in any of them
// is accepted.
// conformance:tags viable
func TestMTLSCADirectoryMultipleFiles(t *testing.T) {
	c := harness.NewTLSCerts(t)
	dir := t.TempDir()
	for name, src := range map[string]string{"a-other.pem": c.OtherCert, "z-client.pem": c.ClientCert} {
		b, err := os.ReadFile(src)
		if err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(dir, name), b, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	srv := tlsServer(t, c, "--tls-ca", dir)
	assertTLSTunnel(t, srv.Via(c.ClientAuthArgs("--tls-ca", c.ServerCert)...))
}

// Client log line (client/client.go:136).
// conformance:tags viable
func TestTLSClientCALogLine(t *testing.T) {
	c := harness.NewTLSCerts(t)
	srv := tlsServer(t, c).Via("--tls-ca", c.ServerCert)
	p := harness.StartClient(t, srv, fmt.Sprintf("%d:%s", harness.FreePort(t), harness.StartEcho(t)))
	if want := "TLS verification using CA " + c.ServerCert; !strings.Contains(p.Logs(), want) {
		t.Fatalf("expected %q in client logs:\n%s", want, p.Logs())
	}
}

// --tls-ca replaces the system roots (client/client.go:133-137): the server
// cert is signed by RootCA, which SSL_CERT_FILE makes a system root, yet a
// client given a different --tls-ca must reject it. Whether the system roots
// work without --tls-ca is crs-803's concern.
// conformance:tags viable
func TestTLSClientCAReplacesSystemRoots(t *testing.T) {
	c := harness.NewTLSCerts(t)
	srv := harness.StartServer(t, "--tls-key", c.LeafKey, "--tls-cert", c.LeafCert).At("https://localhost")
	assertTLSRejectedEnv(t, srv.Via("--tls-ca", c.OtherCert), []string{"SSL_CERT_FILE=" + c.RootCA})
}
