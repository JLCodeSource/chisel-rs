package ext_test

// Invite and join (decision 0015 §16): a new box enrols its key with a one-line token and then
// runs from the config file the join wrote.

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/ext"
	"github.com/jpillora/chisel/conformance/harness"
)

// invitingServer is a server that accepts joins, with the VPN and offers on and no identity yet.
type invitingServer struct {
	*harness.Server
	keyfile, identities, invites string
}

func startInvitingServer(t *testing.T) invitingServer {
	t.Helper()
	dir := t.TempDir()
	s := invitingServer{
		keyfile:    filepath.Join(dir, "server.key"),
		identities: filepath.Join(dir, "identities.json"),
		invites:    filepath.Join(dir, "invites.json"),
	}
	keygen := harness.SpawnServer(t, "--keygen", s.keyfile)
	if code := keygen.WaitExit(t, 20*time.Second); code != 0 {
		t.Fatalf("--keygen: %d\n%s", code, keygen.Logs())
	}
	if err := os.WriteFile(s.identities, []byte("{}"), 0o600); err != nil {
		t.Fatal(err)
	}
	s.Server = harness.StartServer(t, harness.Extended("rust", "--keyfile", s.keyfile,
		"--extension-domain", ext.Domain, "--identities", s.identities, "--invites", s.invites,
		"--vpn", "--vpn-offer")...)
	return s
}

// invite runs `chisel invite` for name and returns the token of the `chisel join` line.
func (s invitingServer) invite(t *testing.T, name string, grants ...string) string {
	t.Helper()
	args := append([]string{"invite", name, "--invites", s.invites, "--keyfile", s.keyfile,
		"--url", fmt.Sprintf("http://%s", s.Addr()), "--extension-domain", ext.Domain}, grants...)
	p := harness.Spawn(t, harness.Cmd{Bin: harness.ServerBin(t), Args: args})
	if code := p.WaitExit(t, 20*time.Second); code != 0 {
		t.Fatalf("invite: %d\n%s", code, p.Logs())
	}
	for _, line := range strings.Split(p.Logs(), "\n") {
		if token, ok := strings.CutPrefix(strings.TrimSpace(line), "chisel join "); ok {
			return token
		}
	}
	t.Fatalf("no `chisel join` line:\n%s", p.Logs())
	return ""
}

// join runs `chisel join` and returns its exit code and output.
func join(t *testing.T, token, config string, flags ...string) (int, string) {
	t.Helper()
	args := append([]string{"join", token, "--config", config}, flags...)
	p := harness.Spawn(t, harness.Cmd{Bin: harness.ClientBin(t), Args: args})
	code := p.WaitExit(t, 20*time.Second)
	return code, p.Logs()
}

// fromConfig starts `chisel client` with nothing but its config file.
func fromConfig(t *testing.T, config string) *harness.Proc {
	t.Helper()
	return harness.Spawn(t, harness.Cmd{Bin: harness.ClientBin(t), Args: []string{"client", "--config", config}})
}

// Invite, join, and the joined box reaches the network another joined box offers.
func TestExtJoinAJoinedBoxReachesAnOffer(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	srv := startInvitingServer(t)
	dir := t.TempDir()
	lab, laptop := filepath.Join(dir, "lab", "config.json"), filepath.Join(dir, "laptop", "config.json")

	token := srv.invite(t, "lab", "--offer", "127.0.0.1/32")
	if code, out := join(t, token, lab, "--offer", "127.0.0.1/32"); code != 0 {
		t.Fatalf("join: %d\n%s\n%s", code, out, srv.Logs())
	}
	offerer := fromConfig(t, lab)
	offerer.WaitLog(t, "VPN: offer 127.0.0.1/32 accepted", vpnWait)

	socks := fmt.Sprintf("127.0.0.1:%d", harness.FreePort(t))
	token = srv.invite(t, "laptop", "--reach", "lab:127.0.0.1/32")
	if code, out := join(t, token, laptop, "--socks", socks); code != 0 {
		t.Fatalf("join: %d\n%s\n%s", code, out, srv.Logs())
	}
	consumer := fromConfig(t, laptop)
	consumer.WaitLog(t, "Connected", vpnWait)

	echo := harness.StartEcho(t)
	deadline := time.Now().Add(vpnWait)
	for {
		conn, err := harness.SocksConnect(socks, echo)
		if err == nil {
			defer conn.Close()
			roundTrip(t, conn)
			return
		}
		if time.Now().After(deadline) {
			t.Fatalf("SOCKS5 CONNECT to %s: %v\n%s\n%s", echo, err, consumer.Logs(), srv.Logs())
		}
		time.Sleep(100 * time.Millisecond)
	}
}

// A token works once, and the server's log names the key but never the secret.
func TestExtJoinATokenWorksOnce(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	srv := startInvitingServer(t)
	dir := t.TempDir()
	token := srv.invite(t, "gw")
	if code, out := join(t, token, filepath.Join(dir, "a.json")); code != 0 {
		t.Fatalf("join: %d\n%s\n%s", code, out, srv.Logs())
	}
	srv.WaitLog(t, `join: invite for "gw" used`, vpnWait)
	code, out := join(t, token, filepath.Join(dir, "b.json"))
	if code == 0 {
		t.Fatalf("a used token joined again:\n%s", out)
	}
	ids, err := os.ReadFile(srv.identities)
	if err != nil {
		t.Fatal(err)
	}
	if strings.Count(string(ids), "ssh-ed25519") != 1 {
		t.Fatalf("identities:\n%s", ids)
	}
	if strings.Contains(srv.Logs(), token) {
		t.Fatalf("the token is in the log:\n%s", srv.Logs())
	}
}

// `chisel key send` enrols a key the box already has, and writes no config.
func TestExtJoinKeySendEnrolsAnExistingKey(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	srv := startInvitingServer(t)
	key := harness.NewClientKey(t)
	home := t.TempDir()
	token := srv.invite(t, "old", "--remote", ".*")
	p := harness.Spawn(t, harness.Cmd{Bin: harness.ClientBin(t),
		Args: []string{"key", "send", token, "--identity", key.Path}, Env: []string{"HOME=" + home}})
	if code := p.WaitExit(t, 20*time.Second); code != 0 {
		t.Fatalf("key send: %d\n%s\n%s", code, p.Logs(), srv.Logs())
	}
	if _, err := os.Stat(filepath.Join(home, ".config")); !os.IsNotExist(err) {
		t.Fatalf("key send wrote under HOME: %v", err)
	}
	remote, _ := echoRemote(t)
	c := harness.SpawnClient(t, withKey(srv.Server, key, "--fingerprint", srv.Fingerprint(t)), remote)
	c.WaitLog(t, authenticatedAs("old", key), vpnWait)
}

// Without --invites there is nothing to join: the reserved user is refused like any other.
func TestExtJoinIsOffWithoutInvites(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	srv := startInvitingServer(t)
	srv.Stop()
	closed, _ := identityServer(t, map[string]harness.Identity{}, "--keyfile", srv.keyfile,
		"--extension-domain", ext.Domain)
	invites := srv
	invites.Server = closed
	token := invites.invite(t, "gw")
	if code, out := join(t, token, filepath.Join(t.TempDir(), "c.json")); code == 0 {
		t.Fatalf("joined a server without --invites:\n%s\n%s", out, closed.Logs())
	}
}
