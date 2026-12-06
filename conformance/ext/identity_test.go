package ext_test

// Client key identity (decision 0006): a chisel-rs client with --extended --identity
// authenticates with an ed25519 key that a chisel-rs server's --identities file lists. Keys are
// made per run (harness.NewClientKey), never kept in the repo.

import (
	"fmt"
	"io"
	"net"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// Decision 0006 §4's client lines.
const (
	keyFallback  = "Server did not accept the client key (Go chisel, chisel-rs without --extended/--identities, or key not authorised): using password"
	keyNoPasswd  = "server does not accept client keys, and no --auth password is set"
	keyUnpinned  = "not sending the --auth password to a server that is not pinned"
	identityWait = 10 * time.Second
)

// identityServer starts a chisel-rs server with --extended --identities ids, and flags.
func identityServer(t *testing.T, ids map[string]harness.Identity, flags ...string) (*harness.Server, *harness.IdentitiesFile) {
	t.Helper()
	f := harness.NewIdentitiesFile(t, ids)
	return harness.StartServer(t, harness.Extended("rust", append([]string{"--identities", f.Path}, flags...)...)...), f
}

// withKey returns s with its clients authenticating by key (a chisel-rs client), and flags.
func withKey(s *harness.Server, key harness.ClientKey, flags ...string) *harness.Server {
	return s.Via(harness.Extended("rust", append([]string{"--identity", key.Path}, flags...)...)...)
}

// openedAs is the start of a server's Open line for a session of identity name with key.
func openedAs(name string, key harness.ClientKey) string {
	return "Open (user=" + name + " key=" + key.Fingerprint + " addr="
}

// authenticatedAs is the client's line once the server bound its key to identity name
// (decision 0006 §5).
func authenticatedAs(name string, key harness.ClientKey) string {
	return "Authenticated as identity " + name + " (key " + key.Fingerprint + ")"
}

// failsToConnect runs a client of s with remote until it gives up (--max-retry-count 0), and
// returns its output.
func failsToConnect(t *testing.T, s *harness.Server) string {
	t.Helper()
	remote, _ := echoRemote(t)
	c := harness.SpawnClient(t, s.Via("--max-retry-count", "0"), remote)
	if code := c.WaitExit(t, 20*time.Second); code == 0 {
		t.Fatalf("the client connected:\n%s", c.Logs())
	}
	return c.Logs()
}

// A listed key authenticates as its identity, whose remotes are the session's ACL.
func TestExtIdentityKeyAccepted(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	key := harness.NewClientKey(t)
	echo := harness.StartEcho(t)
	srv, _ := identityServer(t, map[string]harness.Identity{
		"alice": {Keys: []string{key.Public}, Remotes: []string{only(echo)}},
	})
	local := fmt.Sprintf("127.0.0.1:%d", harness.FreePort(t))
	c := harness.StartClient(t, withKey(srv, key), local+":"+echo)
	harness.AssertRoundTrip(t, local)
	srv.WaitLog(t, openedAs("alice", key), identityWait)
	c.WaitLog(t, authenticatedAs("alice", key), identityWait)

	// Another target is outside alice's remotes.
	other := harness.StartEcho(t)
	denied := harness.SpawnClient(t, withKey(srv, key, "--max-retry-count", "0"), fmt.Sprintf("127.0.0.1:%d:%s", harness.FreePort(t), other))
	denied.WaitLog(t, "access to '"+other+"' denied", identityWait)
}

// An unknown key is refused (and logged by the server); with --auth the client says so and
// signs in by password.
func TestExtIdentityUnknownKeyFallsBackToPassword(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	known, stranger := harness.NewClientKey(t), harness.NewClientKey(t)
	srv, _ := identityServer(t, map[string]harness.Identity{"alice": {Keys: []string{known.Public}, Remotes: []string{"*"}}},
		"--authfile", harness.WriteAuthFile(t, "bob", "pass-b", ""))
	remote, local := echoRemote(t)
	c := harness.StartClient(t, withKey(srv, stranger, "--auth", "bob:pass-b", "--fingerprint", srv.Fingerprint(t)), remote)
	harness.AssertRoundTrip(t, local)
	c.WaitLog(t, keyFallback, identityWait)
	if strings.Contains(c.Logs(), "Authenticated as identity") {
		t.Fatalf("a password session claimed an identity:\n%s", c.Logs())
	}
	srv.WaitLog(t, "Login failed for key "+stranger.Fingerprint, identityWait)
	srv.WaitLog(t, "Open (user=bob addr=", identityWait)
}

// Without --fingerprint a refused key is a login failure: the server is unproven, so the
// password is not sent, and the error says how to allow the fallback (crs-wwxa.16).
func TestExtIdentityUnpinnedClientDoesNotSendItsPassword(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	known, stranger := harness.NewClientKey(t), harness.NewClientKey(t)
	srv, _ := identityServer(t, map[string]harness.Identity{"alice": {Keys: []string{known.Public}, Remotes: []string{"*"}}},
		"--authfile", harness.WriteAuthFile(t, "bob", "pass-b", ""))
	logs := failsToConnect(t, withKey(srv, stranger, "--auth", "bob:pass-b"))
	if !strings.Contains(logs, keyUnpinned) || !strings.Contains(logs, "--fingerprint") {
		t.Fatalf("no %q in:\n%s", keyUnpinned, logs)
	}
	if strings.Contains(srv.Logs(), "Open (user=bob") {
		t.Fatalf("the password was sent:\n%s", srv.Logs())
	}
}

// An unknown key without --auth fails, with the reason.
func TestExtIdentityUnknownKeyWithoutPasswordFails(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	known, stranger := harness.NewClientKey(t), harness.NewClientKey(t)
	srv, _ := identityServer(t, map[string]harness.Identity{"alice": {Keys: []string{known.Public}, Remotes: []string{"*"}}})
	if logs := failsToConnect(t, withKey(srv, stranger)); !strings.Contains(logs, keyNoPasswd) {
		t.Fatalf("no %q in:\n%s", keyNoPasswd, logs)
	}
}

// A key presented under another identity's name is refused (decision 0006 §4).
func TestExtIdentityUsernameMismatchIsRefused(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	key := harness.NewClientKey(t)
	srv, _ := identityServer(t, map[string]harness.Identity{"alice": {Keys: []string{key.Public}, Remotes: []string{"*"}}})
	failsToConnect(t, withKey(srv, key, "--auth", "bob:anything"))
	srv.WaitLog(t, fmt.Sprintf("Login failed for key %s as \"bob\": key belongs to \"alice\"", key.Fingerprint), identityWait)
}

// Password users and key identities side by side: each signs in its own way, and only the key
// session's Open line carries a key.
func TestExtIdentityMixedPasswordAndKeyUsers(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	key := harness.NewClientKey(t)
	srv, _ := identityServer(t, map[string]harness.Identity{"alice": {Keys: []string{key.Public}, Remotes: []string{"*"}}},
		"--authfile", harness.WriteAuthFile(t, "bob", "pass-b", ""))
	byKey, keyLocal := echoRemote(t)
	harness.StartClient(t, withKey(srv, key), byKey)
	byPassword, passwordLocal := echoRemote(t)
	harness.StartClient(t, srv.Via("--auth", "bob:pass-b"), byPassword)
	harness.AssertRoundTrip(t, keyLocal)
	harness.AssertRoundTrip(t, passwordLocal)
	srv.WaitLog(t, openedAs("alice", key), identityWait)
	srv.WaitLog(t, "Open (user=bob addr=", identityWait)
}

// With identities and no password users, password sign-in is closed, not Go's open door
// (decision 0006 §4).
func TestExtIdentityKeyOnlyServerRefusesPasswords(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	key := harness.NewClientKey(t)
	srv, _ := identityServer(t, map[string]harness.Identity{"alice": {Keys: []string{key.Public}, Remotes: []string{"*"}}})
	failsToConnect(t, srv.Via("--auth", "anyone:anything"))
	if strings.Contains(srv.Logs(), "Open (") {
		t.Fatalf("a password session opened:\n%s", srv.Logs())
	}
}

// Removing a key from the file, while its session is up, closes that session at once
// (decision 0006 §5), and the key no longer signs in.
func TestExtIdentityRevokedByReloadClosesTheSession(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	key, other := harness.NewClientKey(t), harness.NewClientKey(t)
	srv, f := identityServer(t, map[string]harness.Identity{"alice": {Keys: []string{key.Public}, Remotes: []string{"*"}}})
	remote, local := echoRemote(t)
	harness.StartClient(t, withKey(srv, key), remote)
	harness.AssertRoundTrip(t, local)
	f.Write(t, map[string]harness.Identity{"carol": {Keys: []string{other.Public}, Remotes: []string{"*"}}})
	srv.WaitLog(t, fmt.Sprintf("key %s for identity alice was revoked; closing", key.Fingerprint), identityWait)
	srv.WaitLog(t, "Login failed for key "+key.Fingerprint, identityWait)
}

// Revoking the last identity (the file reloaded as {}) must not open the password door:
// with --identities configured the server never takes Go's open-door path (decision 0006 §4,
// crs-wwxa.20), so any password is still refused.
func TestExtIdentityEmptiedFileDoesNotOpenThePasswordDoor(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	key := harness.NewClientKey(t)
	srv, f := identityServer(t, map[string]harness.Identity{"alice": {Keys: []string{key.Public}, Remotes: []string{"*"}}})
	f.Write(t, map[string]harness.Identity{})
	srv.WaitLogCount(t, "0 identities, 0 keys", 1, identityWait)
	failsToConnect(t, srv.Via("--auth", "anyone:anything"))
	if strings.Contains(srv.Logs(), "Open (") {
		t.Fatalf("a password session opened on an emptied identities file:\n%s", srv.Logs())
	}
}

// A change to an identity's remotes, its key unchanged, applies to new tunnels and leaves the
// session up (decision 0006 §5), as the authfile does for password users.
func TestExtIdentityRemotesChangeAppliesToNewTunnels(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	key := harness.NewClientKey(t)
	echo := harness.StartEcho(t)
	allowed := map[string]harness.Identity{"alice": {Keys: []string{key.Public}, Remotes: []string{only(echo)}}}
	srv, f := identityServer(t, allowed)
	local := fmt.Sprintf("127.0.0.1:%d", harness.FreePort(t))
	harness.StartClient(t, withKey(srv, key), local+":"+echo)
	harness.AssertRoundTrip(t, local)
	f.Write(t, map[string]harness.Identity{"alice": {Keys: []string{key.Public}, Remotes: []string{only("127.0.0.1:1")}}})
	srv.WaitLogCount(t, "1 identities, 1 keys", 2, identityWait)
	if err := tryRoundTrip(local); err == nil {
		t.Fatal("a new tunnel reached a target alice may no longer use")
	}
	if strings.Contains(srv.Logs(), "was revoked") {
		t.Fatalf("an ACL change closed the session:\n%s", srv.Logs())
	}
}

// A reload that does not parse is logged, and the server keeps the identities it had.
func TestExtIdentityInvalidReloadKeepsTheOldIdentities(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	key := harness.NewClientKey(t)
	srv, f := identityServer(t, map[string]harness.Identity{"alice": {Keys: []string{key.Public}, Remotes: []string{"*"}}})
	if err := os.WriteFile(f.Path, []byte(`{"alice": {"keys": [], "remotes": ["*"], "typo": 1}}`), 0o600); err != nil {
		t.Fatal(err)
	}
	srv.WaitLog(t, "Failed to reload the identities file", identityWait)
	remote, local := echoRemote(t)
	harness.StartClient(t, withKey(srv, key), remote)
	harness.AssertRoundTrip(t, local)
	srv.WaitLog(t, openedAs("alice", key), identityWait)
}

// tryRoundTrip is harness.AssertRoundTrip as an error, for a tunnel expected to fail.
func tryRoundTrip(addr string) error {
	c, err := net.DialTimeout("tcp", addr, 5*time.Second)
	if err != nil {
		return err
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(5 * time.Second))
	msg := []byte("after the change")
	if _, err := c.Write(msg); err != nil {
		return err
	}
	_, err = io.ReadFull(c, make([]byte, len(msg)))
	return err
}

// Identity on the last hop of a chain (decision 0012): the jump hop is a plain server, and the
// last one binds the client's key.
func TestExtIdentityOnTheLastHopOfAChain(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	key := harness.NewClientKey(t)
	a := harness.StartServer(t)
	last, _ := identityServer(t, map[string]harness.Identity{"alice": {Keys: []string{key.Public}, Remotes: []string{"*"}}})
	remote, local := echoRemote(t)
	c := startChain(t, chainVia(last, hops(a), "--identity", key.Path), nil, remote)
	harness.AssertRoundTrip(t, local)
	c.WaitLog(t, "client: "+authenticatedAs("alice", key), identityWait)
	last.WaitLog(t, openedAs("alice", key), identityWait)
	a.WaitLog(t, "Open (user=- addr=", identityWait)
}

// A chisel-rs client with a key against Go chisel (decision 0006 §4): Go refuses the key without
// a word, and the client signs in with --auth and says so.
func TestExtFallbackIdentityGoServerUsesPassword(t *testing.T) {
	harness.RequireCombo(t, "rust", "go")
	key := harness.NewClientKey(t)
	srv := harness.StartServer(t, "--authfile", harness.WriteAuthFile(t, "bob", "pass-b", ""))
	remote, local := echoRemote(t)
	c := harness.StartClient(t, withKey(srv, key, "--auth", "bob:pass-b", "--fingerprint", srv.Fingerprint(t)), remote)
	harness.AssertRoundTrip(t, local)
	c.WaitLog(t, keyFallback, identityWait)
	srv.WaitLog(t, "Open (user=bob addr=", identityWait)
}

// The same without --auth: the client fails, with the reason.
func TestExtFallbackIdentityGoServerWithoutPasswordFails(t *testing.T) {
	harness.RequireCombo(t, "rust", "go")
	key := harness.NewClientKey(t)
	srv := harness.StartServer(t, "--authfile", harness.WriteAuthFile(t, "bob", "pass-b", ""))
	if logs := failsToConnect(t, withKey(srv, key)); !strings.Contains(logs, keyNoPasswd) {
		t.Fatalf("no %q in:\n%s", keyNoPasswd, logs)
	}
}

// A Go client against a chisel-rs server with identities signs in by password exactly as
// before, and its Open line is Go's.
func TestExtFallbackIdentityGoClientUsesPassword(t *testing.T) {
	harness.RequireCombo(t, "go", "rust")
	key := harness.NewClientKey(t)
	srv, _ := identityServer(t, map[string]harness.Identity{"alice": {Keys: []string{key.Public}, Remotes: []string{"*"}}},
		"--authfile", harness.WriteAuthFile(t, "bob", "pass-b", ""))
	remote, local := echoRemote(t)
	harness.StartClient(t, srv.Via("--auth", "bob:pass-b"), remote)
	harness.AssertRoundTrip(t, local)
	srv.WaitLog(t, "Open (user=bob addr=", identityWait)
}
