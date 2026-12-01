package conformance_test

import (
	"fmt"
	"net"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// Ported from test/e2e/tls_test.go (TestTLS, TestMTLS, TestTLSMissingClientCert,
// TestTLSMissingClientCA) plus the skip-verify and flag-validation cases the
// original does not cover. Certificates are generated per test by
// harness.NewTLSCerts; nothing here imports chisel packages.

// tlsServer starts a TLS server; extra args (e.g. --tls-ca) are appended.
func tlsServer(t *testing.T, c *harness.TLSCerts, extra ...string) *harness.Server {
	t.Helper()
	args := append([]string{"--tls-key", c.ServerKey, "--tls-cert", c.ServerCert}, extra...)
	return harness.StartServer(t, args...).At("https://localhost")
}

// assertTLSTunnel runs the original e2e check: a request through the tunnel
// reaches the append server and comes back with the "!" suffix.
func assertTLSTunnel(t *testing.T, srv *harness.Server) {
	t.Helper()
	assertTLSTunnelEnv(t, srv, nil)
}

// assertTLSTunnelEnv is assertTLSTunnel with extra client environment.
func assertTLSTunnelEnv(t *testing.T, srv *harness.Server, env []string) {
	t.Helper()
	file := harness.StartAppendServer(t)
	local := harness.FreePort(t)
	harness.StartClientEnv(t, srv, env, fmt.Sprintf("%d:127.0.0.1:%s", local, file.Port))
	harness.WaitPort(t, fmt.Sprintf("127.0.0.1:%d", local), portWait)
	if got := harness.Post(t, fmt.Sprintf("http://localhost:%d", local), "foo"); got != "foo!" {
		t.Fatalf("expected exclamation mark added, got %q", got)
	}
}

// assertTLSRejected fails unless the client logs a connection error, never
// reports "Connected", and carries no data (the client listens locally
// before the tunnel is up, so the port itself may be open).
func assertTLSRejected(t *testing.T, srv *harness.Server) {
	t.Helper()
	assertTLSRejectedEnv(t, srv, nil)
}

// assertTLSRejectedEnv is assertTLSRejected with extra client environment.
func assertTLSRejectedEnv(t *testing.T, srv *harness.Server, env []string) {
	t.Helper()
	echo := harness.StartEcho(t)
	local := harness.FreePort(t)
	c := harness.SpawnClientEnv(t, srv, env, fmt.Sprintf("%d:%s", local, echo))
	c.WaitLog(t, "Connection error", 10*time.Second)
	if strings.Contains(c.Logs(), "Connected") {
		t.Fatalf("client connected despite TLS failure:\n%s", c.Logs())
	}
	assertNoTunnel(t, fmt.Sprintf("127.0.0.1:%d", local))
}

// assertNoTunnel fails if bytes written to addr are echoed back.
func assertNoTunnel(t *testing.T, addr string) {
	t.Helper()
	c, err := net.DialTimeout("tcp", addr, time.Second)
	if err != nil {
		return
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(time.Second))
	c.Write([]byte("ping"))
	if n, _ := c.Read(make([]byte, 4)); n > 0 {
		t.Fatalf("data flowed through a tunnel that should be rejected")
	}
}

// conformance:tags viable
func TestTLS(t *testing.T) {
	c := harness.NewTLSCerts(t)
	assertTLSTunnel(t, tlsServer(t, c).Via("--tls-ca", c.ServerCert))
}

// conformance:tags viable
func TestTLSServerLogsHTTPS(t *testing.T) {
	c := harness.NewTLSCerts(t)
	srv := harness.StartServer(t, "--tls-key", c.ServerKey, "--tls-cert", c.ServerCert)
	if !strings.Contains(srv.Logs(), "Listening on https://") {
		t.Fatalf("expected an https listener in logs:\n%s", srv.Logs())
	}
}

// conformance:tags viable
func TestTLSSkipVerify(t *testing.T) {
	c := harness.NewTLSCerts(t)
	srv := tlsServer(t, c).Via("--tls-skip-verify")
	assertTLSTunnel(t, srv)
}

// conformance:tags viable
func TestTLSSkipVerifyLogsWarning(t *testing.T) {
	c := harness.NewTLSCerts(t)
	srv := tlsServer(t, c).Via("--tls-skip-verify")
	p := harness.StartClient(t, srv, fmt.Sprintf("%d:%s", harness.FreePort(t), harness.StartEcho(t)))
	if !strings.Contains(p.Logs(), "TLS verification disabled") {
		t.Fatalf("expected 'TLS verification disabled' in client logs:\n%s", p.Logs())
	}
}

// conformance:tags viable
func TestTLSSelfSignedRejectedWithoutCA(t *testing.T) {
	c := harness.NewTLSCerts(t)
	assertTLSRejected(t, tlsServer(t, c))
}

// conformance:tags viable
func TestTLSWrongCARejected(t *testing.T) {
	c := harness.NewTLSCerts(t)
	assertTLSRejected(t, tlsServer(t, c).Via("--tls-ca", c.OtherCert))
}

// conformance:tags viable
func TestTLSCASignedServerCert(t *testing.T) {
	c := harness.NewTLSCerts(t)
	srv := harness.StartServer(t, "--tls-key", c.LeafKey, "--tls-cert", c.LeafCert).At("https://localhost")
	assertTLSTunnel(t, srv.Via("--tls-ca", c.RootCA))
}

// conformance:tags viable
func TestMTLS(t *testing.T) {
	c := harness.NewTLSCerts(t)
	srv := tlsServer(t, c, "--tls-ca", c.ClientCert)
	assertTLSTunnel(t, srv.Via(c.ClientAuthArgs("--tls-ca", c.ServerCert)...))
}

// The original TestMTLS points the server's --tls-ca at a directory holding
// the client certificate.
// conformance:tags viable
func TestMTLSCADirectory(t *testing.T) {
	c := harness.NewTLSCerts(t)
	srv := tlsServer(t, c, "--tls-ca", c.ClientCertDir)
	assertTLSTunnel(t, srv.Via(c.ClientAuthArgs("--tls-ca", c.ServerCert)...))
}

// conformance:tags viable
func TestTLSMissingClientCert(t *testing.T) {
	c := harness.NewTLSCerts(t)
	srv := tlsServer(t, c, "--tls-ca", c.ClientCert)
	assertTLSRejected(t, srv.Via("--tls-ca", c.ServerCert))
}

// The server trusts a CA that did not issue the client certificate.
// conformance:tags viable
func TestTLSMissingClientCA(t *testing.T) {
	c := harness.NewTLSCerts(t)
	srv := tlsServer(t, c, "--tls-ca", c.ServerCert)
	assertTLSRejected(t, srv.Via(c.ClientAuthArgs("--tls-ca", c.ServerCert)...))
}

// conformance:tags viable
func TestMTLSWithSkipVerify(t *testing.T) {
	c := harness.NewTLSCerts(t)
	srv := tlsServer(t, c, "--tls-ca", c.ClientCert)
	assertTLSTunnel(t, srv.Via(c.ClientAuthArgs("--tls-skip-verify")...))
}

// conformance:tags viable
func TestTLSClientCertWithoutKeyIsFatal(t *testing.T) {
	c := harness.NewTLSCerts(t)
	p := spawnBadClient(t, tlsServer(t, c).Via("--tls-ca", c.ServerCert, "--tls-cert", c.ClientCert))
	assertFatal(t, p, "Please specify client BOTH cert and key")
}

// conformance:tags viable
func TestTLSClientMissingCAFileIsFatal(t *testing.T) {
	c := harness.NewTLSCerts(t)
	missing := filepath.Join(t.TempDir(), "nope.pem")
	p := spawnBadClient(t, tlsServer(t, c).Via("--tls-ca", missing))
	assertFatal(t, p, "Failed to load file")
}

// conformance:tags viable
func TestTLSClientInvalidCAPEMIsFatal(t *testing.T) {
	c := harness.NewTLSCerts(t)
	bad := filepath.Join(t.TempDir(), "bad.pem")
	if err := os.WriteFile(bad, []byte("not a pem"), 0o600); err != nil {
		t.Fatal(err)
	}
	p := spawnBadClient(t, tlsServer(t, c).Via("--tls-ca", bad))
	assertFatal(t, p, "Failed to decode PEM")
}

// conformance:tags viable
func TestTLSServerMissingCertFileIsFatal(t *testing.T) {
	c := harness.NewTLSCerts(t)
	p := spawnBadServer(t,
		"--tls-key", c.ServerKey, "--tls-cert", filepath.Join(t.TempDir(), "nope.crt"))
	assertFatal(t, p, "no such file")
}

// conformance:tags viable
func TestTLSServerMissingCAIsFatal(t *testing.T) {
	c := harness.NewTLSCerts(t)
	p := spawnBadServer(t,
		"--tls-key", c.ServerKey, "--tls-cert", c.ServerCert, "--tls-ca", filepath.Join(t.TempDir(), "nope"))
	assertFatal(t, p, "no such file")
}

// spawnBadServer spawns a server on a free port, for flag-validation cases
// where it must exit before listening.
func spawnBadServer(t *testing.T, args ...string) *harness.Proc {
	t.Helper()
	return harness.SpawnServer(t, append([]string{"--port", fmt.Sprint(harness.FreePort(t))}, args...)...)
}

// spawnBadClient spawns a client with a dummy remote, for flag-validation
// cases where it must exit before connecting.
func spawnBadClient(t *testing.T, srv *harness.Server) *harness.Proc {
	t.Helper()
	return harness.SpawnClient(t, srv, fmt.Sprintf("%d:127.0.0.1:9", harness.FreePort(t)))
}

// assertFatal fails unless p exits non-zero with substr in its logs.
func assertFatal(t *testing.T, p *harness.Proc, substr string) {
	t.Helper()
	if code := p.WaitExit(t, 10*time.Second); code == 0 {
		t.Fatalf("expected non-zero exit, logs:\n%s", p.Logs())
	}
	if !strings.Contains(p.Logs(), substr) {
		t.Fatalf("expected %q in logs:\n%s", substr, p.Logs())
	}
}
