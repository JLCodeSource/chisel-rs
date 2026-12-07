package conformance_test

import (
	"fmt"

	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// Ported from test/e2e/auth_test.go (TestAuth). The original's TODOs (failed
// auth, auth file) are covered by the extra tests below.

// conformance:tags mvp
func TestAuth(t *testing.T) {
	file := harness.StartAppendServer(t)
	p1, p2 := harness.FreePort(t), harness.FreePort(t)
	srv := harness.StartServer(t, "--key", "foobar", "--auth", "foo:bar")
	harness.StartClient(t, srv.Via("--auth", "foo:bar"),
		fmt.Sprintf("0.0.0.0:%d:127.0.0.1:%s", p1, file.Port),
		fmt.Sprintf("0.0.0.0:%d:localhost:%s", p2, file.Port))
	harness.AssertAppendPost(t, p1, "foo")
	harness.AssertAppendPost(t, p2, "bar")
}

// assertAuthRejected fails unless the client reports an authentication failure
// and the server logs the failed login, and never reports "Connected".
func assertAuthRejected(t *testing.T, srv *harness.Server, c *harness.Proc, user string) {
	t.Helper()
	c.WaitLog(t, "Authentication failed", 10*time.Second)
	srv.WaitLog(t, fmt.Sprintf("Login failed for user %q", user), 10*time.Second)
	if strings.Contains(c.Logs(), "Connected") {
		t.Fatalf("client connected despite bad credentials:\n%s", c.Logs())
	}
}

// conformance:tags mvp
func TestAuthWrongPasswordRejected(t *testing.T) {
	echo := harness.StartEcho(t)
	srv := harness.StartServer(t, "--auth", "foo:bar")
	c := harness.SpawnClient(t, srv.Via("--auth", "foo:wrong"), freeRemote(t, echo))
	assertAuthRejected(t, srv, c, "foo")
}

// conformance:tags mvp
func TestAuthMissingCredentialsRejected(t *testing.T) {
	echo := harness.StartEcho(t)
	srv := harness.StartServer(t, "--auth", "foo:bar")
	c := harness.SpawnClient(t, srv, freeRemote(t, echo))
	assertAuthRejected(t, srv, c, "")
}

// conformance:tags mvp
func TestAuthUnknownUserRejected(t *testing.T) {
	echo := harness.StartEcho(t)
	srv := harness.StartServer(t, "--auth", "foo:bar")
	c := harness.SpawnClient(t, srv.Via("--auth", "mallory:bar"), freeRemote(t, echo))
	assertAuthRejected(t, srv, c, "mallory")
}

// conformance:tags mvp
func TestAuthFromEnvironment(t *testing.T) {
	echo := harness.StartEcho(t)
	local := harness.FreePort(t)
	srv := harness.StartServerEnv(t, []string{"AUTH=env:secret"})
	harness.StartClientEnv(t, srv, []string{"AUTH=env:secret"}, fmt.Sprintf("127.0.0.1:%d:%s", local, echo))
	a := fmt.Sprintf("127.0.0.1:%d", local)
	harness.WaitPort(t, a, harness.PortWait)
	harness.AssertRoundTrip(t, a)
}

// conformance:tags mvp
func TestAuthFile(t *testing.T) {
	echo := harness.StartEcho(t)
	af := harness.WriteAuthFile(t, "alice", "s3cret", "")
	srv := harness.StartServer(t, "--authfile", af)
	bad := harness.SpawnClient(t, srv.Via("--auth", "alice:nope"), freeRemote(t, echo))
	assertAuthRejected(t, srv, bad, "alice")
	harness.AssertTunnel(t, srv.Via("--auth", "alice:s3cret"))
}

// The original test notes that an auth string without a colon used to
// silently disable auth; it must be a fatal error instead.
// conformance:tags mvp
func TestServerInvalidAuthStringIsFatal(t *testing.T) {
	p := harness.SpawnServer(t, "--port", fmt.Sprint(harness.FreePort(t)), "--auth", "../bench/userfile")
	if code := p.WaitExit(t, 10*time.Second); code == 0 {
		t.Fatalf("expected non-zero exit, logs:\n%s", p.Logs())
	}
	if !strings.Contains(p.Logs(), "invalid auth string") {
		t.Fatalf("expected 'invalid auth string' in logs:\n%s", p.Logs())
	}
}

// conformance:tags mvp
func TestServerMissingAuthFileIsFatal(t *testing.T) {
	p := harness.SpawnServer(t, "--port", fmt.Sprint(harness.FreePort(t)), "--authfile", filepath.Join(t.TempDir(), "nope.json"))
	if code := p.WaitExit(t, 10*time.Second); code == 0 {
		t.Fatalf("expected non-zero exit, logs:\n%s", p.Logs())
	}
	if !strings.Contains(p.Logs(), "Failed to read auth file") {
		t.Fatalf("expected 'Failed to read auth file' in logs:\n%s", p.Logs())
	}
}

// A rejected login is an ssh handshake failure: after "Authentication failed"
// the client logs "Connection error: ssh: handshake failed: ssh: unable to
// authenticate, attempted methods [none password], no supported methods
// remain" (client/client_connect.go:108-120).
//
// conformance:tags mvp
func TestAuthWrongPasswordLogsHandshakeFailed(t *testing.T) {
	echo := harness.StartEcho(t)
	srv := harness.StartServer(t, "--auth", "foo:bar")
	c := harness.SpawnClient(t, srv.Via("--auth", "foo:wrong"), freeRemote(t, echo))
	c.WaitLog(t, "Connection error: ssh: handshake failed: ssh: unable to authenticate, attempted methods [none password], no supported methods remain", 10*time.Second)
}

// The server's only SSH auth method is password (server/server.go:118: just a
// PasswordCallback), so after a failed attempt it lists "password" alone: a
// client that could also do publickey or keyboard-interactive never gets to
// try them. Seen only by a raw SSH peer; Go's client always uses a password.
//
// B-183
// conformance:tags parity
func TestServerOffersOnlyPasswordAuth(t *testing.T) {
	srv := harness.StartServer(t, "--auth", "foo:bar")
	if got, want := harness.SSHAuthMethodsOffered(t, srv.Port), []string{"password"}; !slices.Equal(got, want) {
		t.Fatalf("server advertises %v, want only %v", got, want)
	}
}

// After a refused password the server lists "password" again (Go's failureMsg.Methods, from
// its only PasswordCallback): a client may try another password, as with a real sshd. Only a
// raw SSH peer sees the list; x/crypto's client never retries a method.
//
// B-183
// conformance:tags parity
func TestServerListsPasswordAfterAWrongPassword(t *testing.T) {
	srv := harness.StartServer(t, "--auth", "foo:bar")
	got := harness.SSHAuthFailures(t, srv.Port, "foo", "wrong", "wrong again")
	want := [][]string{{"password"}, {"password"}, {"password"}}
	if len(got) != len(want) {
		t.Fatalf("method lists %v, want %v", got, want)
	}
	for i := range want {
		if !slices.Equal(got[i], want[i]) {
			t.Fatalf("failure %d lists %v, want %v (all: %v)", i, got[i], want[i], got)
		}
	}
}
