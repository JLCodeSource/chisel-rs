package conformance_test

import (
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// serverProc spawns `chisel server args...` with env and returns it without waiting.
func serverProc(t *testing.T, env []string, args ...string) *harness.Proc {
	t.Helper()
	return harness.Spawn(t, harness.Cmd{Bin: harness.ServerBin(t), Args: append([]string{"server"}, args...), Env: env})
}

func fingerprintOf(t *testing.T, p *harness.Proc) string {
	t.Helper()
	return (&harness.Server{Proc: p}).Fingerprint(t)
}

// B-020 B-151
// conformance:tags viable
func TestServerHostFromEnvironment(t *testing.T) {
	port := harness.FreePort(t)
	p := serverProc(t, []string{"HOST=127.0.0.1"}, "--port", fmt.Sprint(port))
	p.WaitLog(t, fmt.Sprintf("Listening on http://127.0.0.1:%d", port), 10*time.Second)
}

// B-020
// conformance:tags viable
func TestServerHostFlagBeatsEnvironment(t *testing.T) {
	port := harness.FreePort(t)
	p := serverProc(t, []string{"HOST=203.0.113.9"}, "--host", "127.0.0.1", "--port", fmt.Sprint(port))
	p.WaitLog(t, fmt.Sprintf("Listening on http://127.0.0.1:%d", port), 10*time.Second)
}

// B-020 (empty HOST is unset)
// conformance:tags viable
func TestServerEmptyHostEnvironmentIsUnset(t *testing.T) {
	port := harness.FreePort(t)
	p := serverProc(t, []string{"HOST="}, "--port", fmt.Sprint(port))
	p.WaitLog(t, fmt.Sprintf("Listening on http://0.0.0.0:%d", port), 10*time.Second)
}

// B-021 B-152
// conformance:tags viable
func TestServerPortFromEnvironment(t *testing.T) {
	port := harness.FreePort(t)
	p := serverProc(t, []string{"PORT=" + fmt.Sprint(port), "HOST=127.0.0.1"})
	p.WaitLog(t, fmt.Sprintf("Listening on http://127.0.0.1:%d", port), 10*time.Second)
	harness.WaitPort(t, fmt.Sprintf("127.0.0.1:%d", port), 5*time.Second)
}

// B-021
// conformance:tags viable
func TestServerPortFlagBeatsEnvironment(t *testing.T) {
	port, other := harness.FreePort(t), harness.FreePort(t)
	p := serverProc(t, []string{"PORT=" + fmt.Sprint(other), "HOST=127.0.0.1"}, "-p", fmt.Sprint(port))
	p.WaitLog(t, fmt.Sprintf("Listening on http://127.0.0.1:%d", port), 10*time.Second)
}

// B-022
// conformance:tags viable
func TestServerInvalidPortIsFatal(t *testing.T) {
	p := serverProc(t, nil, "--port", "99999")
	if code := p.WaitExit(t, 10*time.Second); code == 0 {
		t.Fatalf("exit 0, want failure:\n%s", p.Logs())
	}
	assertContains(t, "logs", p.Logs(), "invalid port")
}

// B-022 (Go logs the fingerprint first, then fails with exit 1)
// conformance:tags parity
func TestServerInvalidPortExitsOneAfterFingerprint(t *testing.T) {
	p := serverProc(t, nil, "--port", "99999")
	if code := p.WaitExit(t, 10*time.Second); code != 1 {
		t.Fatalf("exit %d, want 1:\n%s", code, p.Logs())
	}
	assertContains(t, "logs", p.Logs(), "server: Fingerprint ", "listen tcp: address 99999: invalid port")
}

// B-023
// conformance:tags viable
func TestKeygenWritesKeyFileMode0600(t *testing.T) {
	path := filepath.Join(t.TempDir(), "k.key")
	r := run(t, harness.ServerBin(t), "server", "--keygen", path)
	if r.Code != 0 || r.Stdout != "" {
		t.Fatalf("want silent success, got %+v", r)
	}
	st, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	if st.Mode().Perm() != 0o600 {
		t.Fatalf("mode %v, want 0600", st.Mode().Perm())
	}
	b, _ := os.ReadFile(path)
	if !strings.HasPrefix(string(b), "ck-") {
		t.Fatalf("key file does not start with ck-: %q", b)
	}
}

// B-023
// conformance:tags viable
func TestKeygenStdoutSeededIsDeterministic(t *testing.T) {
	bin := harness.ServerBin(t)
	a := run(t, bin, "server", "--keygen", "-", "--key", "seed-one")
	b := run(t, bin, "server", "--keygen", "-", "--key", "seed-one")
	c := run(t, bin, "server", "--keygen", "-", "--key", "seed-two")
	if a.Code != 0 || !strings.HasPrefix(a.Stdout, "ck-") || strings.HasSuffix(a.Stdout, "\n") {
		t.Fatalf("want bare ck- key on stdout, got %+v", a)
	}
	if a.Stdout != b.Stdout || a.Stdout == c.Stdout {
		t.Fatalf("seeded keys: same seed %q vs %q, other seed %q", a.Stdout, b.Stdout, c.Stdout)
	}
}

// B-023 B-031 (--keygen runs before any environment fallback)
// conformance:tags viable
func TestKeygenIgnoresChiselKeyEnvironment(t *testing.T) {
	bin := harness.ServerBin(t)
	plain := run(t, bin, "server", "--keygen", "-", "--key", "seed-one")
	r := harness.Run(t, harness.Cmd{Bin: bin, Args: []string{"server", "--keygen", "-"}, Env: []string{"CHISEL_KEY=seed-one"}}, 10*time.Second)
	if r.Code != 0 || r.Stdout == plain.Stdout {
		t.Fatalf("CHISEL_KEY must not seed --keygen; got %q (seeded: %q)", r.Stdout, plain.Stdout)
	}
}

// B-024
// conformance:tags parity
func TestServerKeyFlagLogsDeprecation(t *testing.T) {
	p := serverProc(t, nil, "--port", fmt.Sprint(harness.FreePort(t)), "--key", "abc")
	p.WaitLog(t, "Listening", 10*time.Second)
	assertContains(t, "logs", p.Logs(), "Option `--key` is deprecated",
		"Please use `chisel server --keygen /file/path`")
}

// B-024 (only the flag warns, not $CHISEL_KEY)
// conformance:tags parity
func TestServerKeyEnvironmentDoesNotWarn(t *testing.T) {
	p := serverProc(t, []string{"CHISEL_KEY=abc"}, "--port", fmt.Sprint(harness.FreePort(t)))
	p.WaitLog(t, "Listening", 10*time.Second)
	if strings.Contains(p.Logs(), "deprecated") {
		t.Fatalf("unexpected deprecation:\n%s", p.Logs())
	}
}

// B-027 (rejection without --reverse)
// conformance:tags viable
func TestReverseRejectedWithoutFlag(t *testing.T) {
	srv := harness.StartServer(t)
	c := harness.SpawnClient(t, srv.Via("--max-retry-count", "0"), fmt.Sprintf("R:%d:127.0.0.1:1", harness.FreePort(t)))
	if code := c.WaitExit(t, 10*time.Second); code == 0 {
		t.Fatalf("client exit 0, want failure:\n%s", c.Logs())
	}
	assertContains(t, "client logs", c.Logs(), "Reverse port forwarding not enabled on server")
}

// B-027 (startup line)
// conformance:tags parity
func TestServerReverseLogsEnabled(t *testing.T) {
	srv := harness.StartServer(t, "--reverse")
	assertContains(t, "server logs", srv.Logs(), "server: Reverse tunnelling enabled")
}

// B-028
// conformance:tags viable
func TestServerKeepaliveNeedsUnit(t *testing.T) {
	p := serverProc(t, nil, "--port", fmt.Sprint(harness.FreePort(t)), "--keepalive", "5")
	if code := p.WaitExit(t, 10*time.Second); code == 0 {
		t.Fatalf("--keepalive 5 (no unit) must fail:\n%s", p.Logs())
	}
	for _, v := range []string{"0s", "5s", "2m"} {
		srv := harness.StartServer(t, "--keepalive", v)
		harness.AssertTunnel(t, srv)
	}
}

// B-029
// conformance:tags parity
func TestServerPidFile(t *testing.T) {
	dir := t.TempDir()
	port := harness.FreePort(t)
	p := harness.Spawn(t, harness.Cmd{Bin: harness.ServerBin(t), Args: []string{"server", "--port", fmt.Sprint(port), "--pid"}, Dir: dir})
	p.WaitLog(t, "Listening", 10*time.Second)
	path := filepath.Join(dir, "chisel.pid")
	b, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("no pid file: %v", err)
	}
	if string(b) != strconv.Itoa(p.Pid()) {
		t.Fatalf("pid file %q, want %d (decimal, no newline)", b, p.Pid())
	}
	if st, _ := os.Stat(path); st.Mode().Perm() != 0o644 {
		t.Fatalf("pid file mode %v, want 0644", st.Mode().Perm())
	}
}

// B-154 B-031 B-063
// conformance:tags viable
func TestServerKeyFileFromEnvironment(t *testing.T) {
	key := harness.KeyGen(t)
	viaFlag := serverProc(t, nil, "--port", fmt.Sprint(harness.FreePort(t)), "--keyfile", key)
	viaFlag.WaitLog(t, "Listening", 10*time.Second)
	viaEnv := serverProc(t, []string{"CHISEL_KEY_FILE=" + key}, "--port", fmt.Sprint(harness.FreePort(t)))
	viaEnv.WaitLog(t, "Listening", 10*time.Second)
	if a, b := fingerprintOf(t, viaFlag), fingerprintOf(t, viaEnv); a != b {
		t.Fatalf("CHISEL_KEY_FILE fingerprint %s != --keyfile fingerprint %s", b, a)
	}
}

// B-063 (inline ck- string accepted as --keyfile)
// conformance:tags viable
func TestServerKeyFileAcceptsInlineKey(t *testing.T) {
	key := harness.KeyGen(t)
	raw, err := os.ReadFile(key)
	if err != nil {
		t.Fatal(err)
	}
	file := serverProc(t, nil, "--port", fmt.Sprint(harness.FreePort(t)), "--keyfile", key)
	file.WaitLog(t, "Listening", 10*time.Second)
	inline := serverProc(t, nil, "--port", fmt.Sprint(harness.FreePort(t)), "--keyfile", strings.TrimSpace(string(raw)))
	inline.WaitLog(t, "Listening", 10*time.Second)
	if a, b := fingerprintOf(t, file), fingerprintOf(t, inline); a != b {
		t.Fatalf("inline key fingerprint %s != file fingerprint %s", b, a)
	}
}

// B-063 (failures)
// conformance:tags viable
func TestServerKeyFileErrorsAreFatal(t *testing.T) {
	bad := filepath.Join(t.TempDir(), "bad.pem")
	if err := os.WriteFile(bad, []byte("not a pem\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	cases := map[string]struct{ keyfile, want string }{
		"unreadable": {filepath.Join(t.TempDir(), "missing.key"), "Failed to read key file"},
		"bad-ck":     {"ck-garbage", "Invalid chisel key"},
		"not-pem":    {bad, "Failed to parse key"},
	}
	for name, c := range cases {
		t.Run(name, func(t *testing.T) {
			p := serverProc(t, nil, "--port", fmt.Sprint(harness.FreePort(t)), "--keyfile", c.keyfile)
			if code := p.WaitExit(t, 10*time.Second); code != 1 {
				t.Fatalf("exit %d, want 1:\n%s", code, p.Logs())
			}
			assertContains(t, "logs", p.Logs(), "server: "+c.want)
		})
	}
}

// B-081
// conformance:tags viable
func TestServerHalfTLSConfigurationStaysPlainHTTP(t *testing.T) {
	for _, flag := range []string{"--tls-key", "--tls-cert"} {
		t.Run(flag, func(t *testing.T) {
			port := harness.FreePort(t)
			p := serverProc(t, nil, "--port", fmt.Sprint(port), flag, filepath.Join(t.TempDir(), "nonexistent.pem"))
			p.WaitLog(t, fmt.Sprintf("Listening on http://0.0.0.0:%d", port), 10*time.Second)
		})
	}
}

// B-142 (startup line when any user is configured)
// conformance:tags parity
func TestServerLogsUserAuthenticationEnabled(t *testing.T) {
	srv := harness.StartServer(t, "--auth", "foo:bar")
	assertContains(t, "server logs", srv.Logs(), "User authentication enabled")
}
