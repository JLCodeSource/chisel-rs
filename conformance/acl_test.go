package conformance_test

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"strings"
	"testing"
	"time"

	"golang.org/x/crypto/ssh"

	"github.com/jpillora/chisel/conformance/harness"
)

// Ported from test/e2e/acl_channel_test.go, acl_reload_test.go and
// share/settings/users_watch_test.go (black-box form), plus the config-time
// ACL error text, `""`/`"*"` patterns, unanchored-regex semantics and the
// authfile error strings (B-071..B-074, B-077).
//
// Original cases accounted for:
//   TestAuthChannelDenied          -> TestACLChannelDenied
//   TestAuthChannelAllowed         -> TestACLChannelAllowed
//   TestNoAuthChannel              -> TestACLNoAuthAllowsAnyChannel
//   TestAuthWildcardChannel        -> TestACLAuthUserHasFullAccess
//   TestAuthSocksChannelDenied/Allowed -> TestSocksChannelDenied/Allowed (socks_test.go);
//                                     here TestACLSocksChannelDeniedReason adds the "access denied" reason
//   TestSocksChannelDenied/Allowed, TestSocksRemoteConfigACL -> socks_test.go
//   TestACLAppliesAfterUserRemoval -> TestAuthFileReloadRemovedUserLosesNewChannels
//   TestWatchWriteInPlace          -> TestAuthFileReloadAddUser (+RemoveUser, ChangePassword)
//   TestWatchRenameOver            -> TestAuthFileReloadRenameOver
//   TestWatchInvalidJSONKeepsUsers -> TestAuthFileReloadInvalidKeepsUsers
//   TestWatchSymlinkSwap           -> TestAuthFileReloadSymlinkSwap
//   TestWatchPinnedUserSurvivesReload -> TestAuthFileReloadKeepsAuthUser

const aclWait = 10 * time.Second

// writeUsers writes an authfile body: {"user:pass": [patterns]}.
func writeUsers(t *testing.T, path string, users map[string][]string) {
	t.Helper()
	b, err := json.Marshal(users)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, b, 0o600); err != nil {
		t.Fatal(err)
	}
}

func usersFile(t *testing.T, users map[string][]string) string {
	t.Helper()
	p := filepath.Join(t.TempDir(), "users.json")
	writeUsers(t, p, users)
	return p
}

// eventually polls cond (bounded, no fixed sleep) and fails with what.
func eventually(t *testing.T, what string, cond func() bool) {
	t.Helper()
	deadline := time.Now().Add(aclWait)
	for !cond() {
		if time.Now().After(deadline) {
			t.Fatalf("timed out after %s: %s", aclWait, what)
		}
		time.Sleep(50 * time.Millisecond)
	}
}

// canLogin reports whether user:pass completes the SSH handshake.
func canLogin(t *testing.T, srv *harness.Server, user, pass string) bool {
	t.Helper()
	sc, err := harness.TryDialSSH(t, srv.Port, user, pass)
	if err != nil {
		return false
	}
	sc.Close()
	return true
}

func eventuallyLogin(t *testing.T, srv *harness.Server, user, pass string) {
	t.Helper()
	eventually(t, fmt.Sprintf("login %s:%s accepted", user, pass), func() bool { return canLogin(t, srv, user, pass) })
}

func eventuallyNoLogin(t *testing.T, srv *harness.Server, user, pass string) {
	t.Helper()
	eventually(t, fmt.Sprintf("login %s:%s refused", user, pass), func() bool { return !canLogin(t, srv, user, pass) })
}

// openTarget opens a raw "chisel" channel to target on sc.
func openTarget(sc *harness.SSHConn, target string) (ssh.Channel, error) {
	ch, reqs, err := sc.OpenChannel("chisel", []byte(target))
	if err != nil {
		return nil, err
	}
	go ssh.DiscardRequests(reqs)
	return ch, nil
}

// assertEchoChannel opens a channel to the echo server at target and
// round-trips a payload.
func assertEchoChannel(t *testing.T, sc *harness.SSHConn, target string) {
	t.Helper()
	ch, err := openTarget(sc, target)
	if err != nil {
		t.Fatalf("channel to %s rejected: %v", target, err)
	}
	defer ch.Close()
	if _, err := ch.Write([]byte("ping")); err != nil {
		t.Fatal(err)
	}
	got := make([]byte, 4)
	if _, err := io.ReadFull(ch, got); err != nil || string(got) != "ping" {
		t.Fatalf("echo through channel: %q %v", got, err)
	}
}

func assertChannelDenied(t *testing.T, sc *harness.SSHConn, target string) {
	t.Helper()
	ch, err := openTarget(sc, target)
	if err == nil {
		ch.Close()
		t.Fatalf("channel to %s was accepted", target)
	}
}

// forwardTo is a forward remote spec on a free local port to target.
func forwardTo(t *testing.T, target string) string {
	t.Helper()
	return fmt.Sprintf("127.0.0.1:%d:%s", harness.FreePort(t), target)
}

// aclSession logs in as user:pass and declares a forward remote to target.
func aclSession(t *testing.T, srv *harness.Server, user, pass, target string) *harness.SSHConn {
	t.Helper()
	sc := harness.DialSSH(t, srv.Port, user, pass)
	t.Cleanup(func() { sc.Close() })
	sc.SendConfig(t, forwardTo(t, target))
	return sc
}

// exactAddr is an anchored pattern matching only addr.
func exactAddr(addr string) string { return "^" + regexp.QuoteMeta(addr) + "$" }

// conformance:tags parity
func TestACLChannelDenied(t *testing.T) {
	allowed, blocked := harness.StartEcho(t), harness.StartEcho(t)
	srv := harness.StartServer(t, "--authfile", usersFile(t, map[string][]string{"user:pass": {exactAddr(allowed)}}))
	sc := aclSession(t, srv, "user", "pass", allowed)
	assertChannelDenied(t, sc, blocked)
}

// conformance:tags parity
func TestACLChannelAllowed(t *testing.T) {
	allowed := harness.StartEcho(t)
	srv := harness.StartServer(t, "--authfile", usersFile(t, map[string][]string{"user:pass": {exactAddr(allowed)}}))
	assertEchoChannel(t, aclSession(t, srv, "user", "pass", allowed), allowed)
}

// With no auth configured every destination is reachable.
// conformance:tags parity
func TestACLNoAuthAllowsAnyChannel(t *testing.T) {
	echo := harness.StartEcho(t)
	srv := harness.StartServer(t)
	assertEchoChannel(t, aclSession(t, srv, "anyone", "anything", echo), echo)
}

// The --auth user has full access.
// conformance:tags parity
func TestACLAuthUserHasFullAccess(t *testing.T) {
	echo := harness.StartEcho(t)
	srv := harness.StartServer(t, "--auth", "admin:secret")
	assertEchoChannel(t, aclSession(t, srv, "admin", "secret", echo), echo)
}

// A socks channel refused by the ACL says "access denied" (not the
// "SOCKS5 is not enabled" guard, since --socks5 is on).
// conformance:tags parity
func TestACLSocksChannelDeniedReason(t *testing.T) {
	allowed := harness.StartEcho(t)
	srv := harness.StartServer(t, "--socks5", "--authfile", usersFile(t, map[string][]string{"user:pass": {exactAddr(allowed)}}))
	sc := aclSession(t, srv, "user", "pass", allowed)
	_, err := openTarget(sc, "socks")
	var openErr *ssh.OpenChannelError
	if !errors.As(err, &openErr) || !strings.Contains(openErr.Message, "access denied") {
		t.Fatalf("socks channel: want 'access denied' rejection, got %v", err)
	}
}

// `""` and `"*"` both mean allow-all, for channels and config-time checks.
// conformance:tags parity
func TestACLEmptyAndStarPatternsAllowAll(t *testing.T) {
	for _, pat := range []string{"", "*"} {
		t.Run(fmt.Sprintf("%q", pat), func(t *testing.T) {
			echo := harness.StartEcho(t)
			srv := harness.StartServer(t, "--authfile", usersFile(t, map[string][]string{"user:pass": {pat}}))
			sc := harness.DialSSH(t, srv.Port, "user", "pass")
			defer sc.Close()
			sc.SendConfig(t, "127.0.0.1:"+fmt.Sprint(harness.FreePort(t))+":10.9.9.9:9")
			assertEchoChannel(t, sc, echo)
		})
	}
}

// A user with an empty pattern list may declare nothing.
// conformance:tags parity
func TestACLEmptyListGrantsNothing(t *testing.T) {
	echo := harness.StartEcho(t)
	srv := harness.StartServer(t, "--authfile", usersFile(t, map[string][]string{"user:pass": {}}))
	sc := harness.DialSSH(t, srv.Port, "user", "pass")
	defer sc.Close()
	ok, reply := sc.TrySendConfig(t, forwardTo(t, echo))
	if ok {
		t.Fatalf("config accepted for a user with no patterns")
	}
	host, port, _ := net.SplitHostPort(echo)
	if want := fmt.Sprintf("access to '%s:%s' denied", host, port); !strings.Contains(reply, want) {
		t.Fatalf("reply %q, want %q", reply, want)
	}
}

// Patterns are unanchored Go regexps: a bare ":port$" matches host:port.
// conformance:tags parity
func TestACLUnanchoredPatternSemantics(t *testing.T) {
	echo, other := harness.StartEcho(t), harness.StartEcho(t)
	_, port, _ := net.SplitHostPort(echo)
	srv := harness.StartServer(t, "--authfile", usersFile(t, map[string][]string{"loose:pass": {":" + port + "$"}}))
	loose := aclSession(t, srv, "loose", "pass", echo)
	assertEchoChannel(t, loose, echo)
	assertChannelDenied(t, loose, other)
}

// An unanchored pattern logs a warning naming pattern and user; a fully
// anchored one does not.
// conformance:tags parity
func TestACLUnanchoredPatternWarns(t *testing.T) {
	echo := harness.StartEcho(t)
	_, port, _ := net.SplitHostPort(echo)
	srv := harness.StartServer(t, "--authfile", usersFile(t, map[string][]string{
		"loose:pass": {":" + port + "$"},
		"tight:pass": {exactAddr(echo)},
	}))
	srv.WaitLog(t, "is unanchored", aclWait)
	if !strings.Contains(srv.Logs(), ":"+port+"$") || !strings.Contains(srv.Logs(), "user loose") {
		t.Fatalf("unanchored warning should name pattern and user:\n%s", srv.Logs())
	}
	if strings.Contains(srv.Logs(), "user tight") {
		t.Fatalf("anchored pattern must not warn:\n%s", srv.Logs())
	}
}

// Config-time denial names the user-address form of each remote.
// conformance:tags parity
func TestACLConfigDeniedMessages(t *testing.T) {
	echo := harness.StartEcho(t)
	host, port, _ := net.SplitHostPort(echo)
	srv := harness.StartServer(t, "--reverse", "--socks5", "--authfile", usersFile(t, map[string][]string{"user:pass": {"^nothing$"}}))
	lp := harness.FreePort(t)
	cases := map[string]string{
		fmt.Sprintf("127.0.0.1:%d:%s", lp, echo):             fmt.Sprintf("access to '%s:%s' denied", host, port),
		fmt.Sprintf("R:127.0.0.1:%d:%s", lp, echo):           fmt.Sprintf("access to 'R:127.0.0.1:%d' denied", lp),
		fmt.Sprintf("%d:socks", lp):                          "access to 'socks' denied",
		fmt.Sprintf("R:%d:socks", lp):                        fmt.Sprintf("access to 'R:127.0.0.1:%d' denied", lp),
		fmt.Sprintf("127.0.0.1:%d:example.invalid:8080", lp): "access to 'example.invalid:8080' denied",
	}
	for remote, want := range cases {
		sc := harness.DialSSH(t, srv.Port, "user", "pass")
		ok, reply := sc.TrySendConfig(t, remote)
		sc.Close()
		if ok || !strings.Contains(reply, want) {
			t.Errorf("remote %q: accepted=%v reply %q, want %q", remote, ok, reply, want)
		}
	}
}

// One denied remote rejects the whole config and is the one named.
// conformance:tags parity
func TestACLConfigOneDeniedRemoteRejectsAll(t *testing.T) {
	allowed, blocked := harness.StartEcho(t), harness.StartEcho(t)
	srv := harness.StartServer(t, "--authfile", usersFile(t, map[string][]string{"user:pass": {exactAddr(allowed)}}))
	sc := harness.DialSSH(t, srv.Port, "user", "pass")
	defer sc.Close()
	ok, reply := sc.TrySendConfig(t,
		forwardTo(t, allowed),
		forwardTo(t, blocked))
	host, port, _ := net.SplitHostPort(blocked)
	if ok || !strings.Contains(reply, fmt.Sprintf("access to '%s:%s' denied", host, port)) {
		t.Fatalf("accepted=%v reply %q", ok, reply)
	}
}

// A real client denied at config time prints the server's reason.
// conformance:tags parity
func TestACLClientReportsDenial(t *testing.T) {
	srv := harness.StartServer(t, "--authfile", usersFile(t, map[string][]string{"user:pass": {}}))
	if got := harness.DeniedAddr(t, srv, "user", "pass", fmt.Sprintf("%d:10.9.9.9:80", harness.FreePort(t))); got != "10.9.9.9:80" {
		t.Fatalf("denied addr %q", got)
	}
}

// Authfile reload ---------------------------------------------------------

// conformance:tags parity
func TestAuthFileReloadAddUser(t *testing.T) {
	f := usersFile(t, map[string][]string{"alice:pw": {"*"}})
	srv := harness.StartServer(t, "--authfile", f)
	if canLogin(t, srv, "bob", "pw2") {
		t.Fatal("bob logged in before being added")
	}
	writeUsers(t, f, map[string][]string{"alice:pw": {"*"}, "bob:pw2": {"*"}})
	eventuallyLogin(t, srv, "bob", "pw2")
	if !canLogin(t, srv, "alice", "pw") {
		t.Fatal("alice lost on reload")
	}
}

// conformance:tags parity
func TestAuthFileReloadRemoveUser(t *testing.T) {
	f := usersFile(t, map[string][]string{"alice:pw": {"*"}, "bob:pw2": {"*"}})
	srv := harness.StartServer(t, "--authfile", f)
	if !canLogin(t, srv, "bob", "pw2") {
		t.Fatal("bob cannot log in initially")
	}
	writeUsers(t, f, map[string][]string{"alice:pw": {"*"}})
	eventuallyNoLogin(t, srv, "bob", "pw2")
	if !canLogin(t, srv, "alice", "pw") {
		t.Fatal("alice lost on reload")
	}
}

// conformance:tags parity
func TestAuthFileReloadChangePassword(t *testing.T) {
	f := usersFile(t, map[string][]string{"alice:old": {"*"}})
	srv := harness.StartServer(t, "--authfile", f)
	writeUsers(t, f, map[string][]string{"alice:new": {"*"}})
	eventuallyLogin(t, srv, "alice", "new")
	if canLogin(t, srv, "alice", "old") {
		t.Fatal("old password still accepted")
	}
}

// Pattern changes apply to new channels of an already-connected client; the
// session itself survives.
// conformance:tags parity
func TestAuthFileReloadChangesPatternsForConnectedClient(t *testing.T) {
	a, b := harness.StartEcho(t), harness.StartEcho(t)
	f := usersFile(t, map[string][]string{"user:pass": {exactAddr(a)}})
	srv := harness.StartServer(t, "--authfile", f)
	sc := aclSession(t, srv, "user", "pass", a)
	assertEchoChannel(t, sc, a)
	assertChannelDenied(t, sc, b)

	writeUsers(t, f, map[string][]string{"user:pass": {exactAddr(b)}})
	eventually(t, "channel to b allowed", func() bool {
		ch, err := openTarget(sc, b)
		if err != nil {
			return false
		}
		ch.Close()
		return true
	})
	assertChannelDenied(t, sc, a)
	assertEchoChannel(t, sc, b)
}

// A user removed by a reload keeps its session but loses new channels.
// conformance:tags parity
func TestAuthFileReloadRemovedUserLosesNewChannels(t *testing.T) {
	echo := harness.StartEcho(t)
	f := usersFile(t, map[string][]string{"user:pass": {exactAddr(echo)}, "keep:pw": {"*"}})
	srv := harness.StartServer(t, "--authfile", f)
	sc := aclSession(t, srv, "user", "pass", echo)
	assertEchoChannel(t, sc, echo)
	writeUsers(t, f, map[string][]string{"keep:pw": {"*"}})
	eventually(t, "new channel denied after removal", func() bool {
		ch, err := openTarget(sc, echo)
		if err == nil {
			ch.Close()
			return false
		}
		return true
	})
	if _, _, err := sc.SendRequest("ping", true, nil); err != nil {
		t.Fatalf("session was killed by the reload: %v", err)
	}
}

// Editors that write a temp file and rename it over the original.
// conformance:tags parity
func TestAuthFileReloadRenameOver(t *testing.T) {
	skipRenameOverOnWindows(t)
	dir := t.TempDir()
	f := filepath.Join(dir, "users.json")
	writeUsers(t, f, map[string][]string{"alice:pw": {"*"}})
	srv := harness.StartServer(t, "--authfile", f)
	tmp := filepath.Join(dir, "users.json.tmp")
	writeUsers(t, tmp, map[string][]string{"bob:pw": {"*"}})
	if err := os.Rename(tmp, f); err != nil {
		t.Fatal(err)
	}
	eventuallyLogin(t, srv, "bob", "pw")
	eventuallyNoLogin(t, srv, "alice", "pw")
}

// Kubernetes-style: the file is a symlink and updates swap a directory
// symlink, so no event names the file itself.
// conformance:tags parity
func TestAuthFileReloadSymlinkSwap(t *testing.T) {
	skipRenameOverOnWindows(t)
	base := t.TempDir()
	for v, u := range map[string]string{"v1": "alice:pw", "v2": "bob:pw"} {
		if err := os.Mkdir(filepath.Join(base, v), 0o700); err != nil {
			t.Fatal(err)
		}
		writeUsers(t, filepath.Join(base, v, "users.json"), map[string][]string{u: {"*"}})
	}
	data := filepath.Join(base, "..data")
	if err := os.Symlink("v1", data); err != nil {
		t.Fatal(err)
	}
	cfg := filepath.Join(base, "users.json")
	if err := os.Symlink(filepath.Join("..data", "users.json"), cfg); err != nil {
		t.Fatal(err)
	}
	srv := harness.StartServer(t, "--authfile", cfg)
	if !canLogin(t, srv, "alice", "pw") {
		t.Fatal("alice cannot log in initially")
	}
	tmp := filepath.Join(base, "..data_tmp")
	if err := os.Symlink("v2", tmp); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(tmp, data); err != nil {
		t.Fatal(err)
	}
	eventuallyLogin(t, srv, "bob", "pw")
	eventuallyNoLogin(t, srv, "alice", "pw")
}

// A corrupt file keeps the old users, logs the failure, and a later valid
// write is still picked up.
// conformance:tags parity
func TestAuthFileReloadInvalidKeepsUsers(t *testing.T) {
	f := usersFile(t, map[string][]string{"alice:pw": {"*"}})
	srv := harness.StartServer(t, "--authfile", f)
	if err := os.WriteFile(f, []byte(`{"truncated`), 0o600); err != nil {
		t.Fatal(err)
	}
	srv.WaitLog(t, "Failed to reload the users configuration: Invalid JSON", aclWait)
	if !canLogin(t, srv, "alice", "pw") {
		t.Fatal("users lost after invalid JSON")
	}
	writeUsers(t, f, map[string][]string{"bob:pw": {"*"}})
	eventuallyLogin(t, srv, "bob", "pw")
}

// The --auth user is pinned: reloads replace authfile users but keep it.
// conformance:tags parity
func TestAuthFileReloadKeepsAuthUser(t *testing.T) {
	f := usersFile(t, map[string][]string{"alice:pw": {"*"}})
	srv := harness.StartServer(t, "--auth", "pinned:pw", "--authfile", f)
	writeUsers(t, f, map[string][]string{"bob:pw": {"*"}})
	eventuallyLogin(t, srv, "bob", "pw")
	eventuallyNoLogin(t, srv, "alice", "pw")
	if !canLogin(t, srv, "pinned", "pw") {
		t.Fatal("--auth user dropped by authfile reload")
	}
}

// The --auth user wins a name clash with an authfile user: the authfile
// entry's password is refused, and the --auth password gets full access
// rather than the authfile entry's patterns, before and after a reload.
// conformance:tags parity
func TestAuthFlagWinsNameClashWithAuthFile(t *testing.T) {
	echo := harness.StartEcho(t)
	f := usersFile(t, map[string][]string{"admin:fromfile": {"^nothing$"}})
	srv := harness.StartServer(t, "--auth", "admin:fromflag", "--authfile", f)
	check := func() {
		t.Helper()
		if canLogin(t, srv, "admin", "fromfile") {
			t.Fatal("authfile password accepted for a user shadowed by --auth")
		}
		assertEchoChannel(t, aclSession(t, srv, "admin", "fromflag", echo), echo)
	}
	check()
	writeUsers(t, f, map[string][]string{"admin:fromfile": {"^nothing$"}, "bob:pw": {"*"}})
	eventuallyLogin(t, srv, "bob", "pw")
	check()
}

// Authfile load errors ----------------------------------------------------

// conformance:tags parity
func TestAuthFileLoadErrors(t *testing.T) {
	cases := map[string]struct{ body, want string }{
		"bad-json":    {`{"alice:pw": [`, "Invalid JSON"},
		"no-colon":    {`{"alice": ["*"]}`, "Invalid user:pass string"},
		"bad-regex":   {`{"alice:pw": ["("]}`, "Invalid address regex"},
		"wrong-shape": {`["alice:pw"]`, "Invalid JSON"},
	}
	for name, c := range cases {
		t.Run(name, func(t *testing.T) {
			f := filepath.Join(t.TempDir(), "users.json")
			if err := os.WriteFile(f, []byte(c.body), 0o600); err != nil {
				t.Fatal(err)
			}
			p := harness.SpawnServer(t, "--port", fmt.Sprint(harness.FreePort(t)), "--authfile", f)
			if code := p.WaitExit(t, 10*time.Second); code == 0 {
				t.Fatalf("expected non-zero exit, logs:\n%s", p.Logs())
			}
			if !strings.Contains(p.Logs(), c.want) {
				t.Fatalf("want %q in logs:\n%s", c.want, p.Logs())
			}
		})
	}
}

// conformance:tags parity
func TestAuthFileLoadingIsLogged(t *testing.T) {
	f := usersFile(t, map[string][]string{"alice:pw": {"*"}})
	srv := harness.StartServer(t, "--authfile", f)
	srv.WaitLog(t, "users: Loading configuration file "+f, aclWait)
}

// skipRenameOverOnWindows: these tests replace the authfile by renaming over it (an editor's save,
// a kubernetes configmap swap). Windows refuses to rename over a file another process has open
// ("Access is denied"), and the server may hold it open while it reloads, so the swap is racy
// there (flaky in rust-go, always failing for the ..data symlink swap on windows-latest). Linux
// and macOS cover the behaviour (docs/conformance-platforms.md).
func skipRenameOverOnWindows(t *testing.T) {
	t.Helper()
	if runtime.GOOS == "windows" {
		t.Skip("windows: renaming over a file the server may hold open fails (Access is denied)")
	}
}
