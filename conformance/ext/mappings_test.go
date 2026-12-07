package ext_test

// Dynamic port mappings (decision 0011): a chisel-rs client with --control changes its
// mappings while it runs, through `chisel mapping`, against a chisel-rs server whose identities
// file gives the client's key a mappings policy. Keys are made per run.

import (
	"bufio"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/ext"
	"github.com/jpillora/chisel/conformance/harness"
)

// loopbackPolicy lets an identity bind reverse mappings on 127.0.0.1 and forward to 127.0.0.0/8,
// on ports 1024 and up, at most 8 at once.
var loopbackPolicy = map[string]any{
	"max":     8,
	"forward": []map[string]any{{"to": "127.0.0.0/8", "ports": "1024-65535"}},
	"reverse": []map[string]any{{"bind": "127.0.0.1", "ports": "1024-65535"}},
}

// mappingsEnv is a running server, the client's control socket and the audit file.
type mappingsEnv struct {
	srv    *harness.Server
	client *harness.Proc
	socket string
	audit  string
}

// startMappings starts a server with --identities (alice: key, policy) and --mappings-audit,
// and a client of key with --control and no static remote.
func startMappings(t *testing.T, policy any) mappingsEnv {
	t.Helper()
	key := harness.NewClientKey(t)
	audit := filepath.Join(t.TempDir(), "audit.jsonl")
	srv, _ := identityServer(t, map[string]harness.Identity{
		"alice": {Keys: []string{key.Public}, Mappings: policy},
	}, "--extension-domain", ext.Domain, "--mappings-audit", audit)
	socket := filepath.Join(t.TempDir(), "control.sock")
	c := harness.StartClient(t, withKey(srv, key, "--extension-domain", ext.Domain, "--control", socket))
	return mappingsEnv{srv: srv, client: c, socket: socket, audit: audit}
}

// mapping runs `chisel mapping --control socket args...`.
func mapping(t *testing.T, socket string, args ...string) harness.Result {
	t.Helper()
	return harness.Run(t, harness.Cmd{
		Bin:  harness.ClientBin(t),
		Args: append([]string{"mapping", "--control", socket}, args...),
	}, 20*time.Second)
}

// mustMapping is mapping, failing the test unless it succeeded.
func mustMapping(t *testing.T, socket string, args ...string) string {
	t.Helper()
	r := mapping(t, socket, args...)
	if r.Code != 0 {
		t.Fatalf("chisel mapping %v exited %d:\n%s%s", args, r.Code, r.Stdout, r.Stderr)
	}
	return r.Stdout
}

// A reverse mapping added at run time is reachable on the server, and gone after remove.
func TestExtMappingsReverseAddReachRemove(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	env := startMappings(t, loopbackPolicy)
	echo := harness.StartEcho(t)
	bind := fmt.Sprintf("127.0.0.1:%d", harness.FreePort(t))
	mustMapping(t, env.socket, "add", "web", "R:"+bind+":"+echo)
	harness.WaitPort(t, bind, harness.PortWait)
	harness.AssertRoundTrip(t, bind)
	if out := mustMapping(t, env.socket, "list"); !strings.Contains(out, "web") || !strings.Contains(out, "active") {
		t.Fatalf("list does not show web as active:\n%s", out)
	}
	mustMapping(t, env.socket, "remove", "web")
	if err := harness.TryWaitPort(bind, 500*time.Millisecond); err == nil {
		t.Fatal("the reverse bind is still open after remove")
	}
	if out := mustMapping(t, env.socket, "list"); strings.Contains(out, "web") {
		t.Fatalf("list still shows web:\n%s", out)
	}
}

// A forward mapping added at run time listens on the client and reaches the target.
func TestExtMappingsForwardAddReach(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	env := startMappings(t, loopbackPolicy)
	echo := harness.StartEcho(t)
	local := fmt.Sprintf("127.0.0.1:%d", harness.FreePort(t))
	mustMapping(t, env.socket, "add", "db", local+":"+echo)
	harness.AssertRoundTrip(t, local)
}

// An unlisted bind (below the allowed ports) and an unlisted destination (outside the allowed
// CIDR) are denied, and nothing is bound.
func TestExtMappingsDeniesUnlistedBindAndDestination(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	env := startMappings(t, loopbackPolicy)
	r := mapping(t, env.socket, "add", "low", "R:127.0.0.1:80:127.0.0.1:3000")
	if r.Code == 0 || !strings.Contains(r.Stderr, "denied") {
		t.Fatalf("a bind on port 80 was not denied (exit %d):\n%s%s", r.Code, r.Stdout, r.Stderr)
	}
	local := fmt.Sprintf("127.0.0.1:%d", harness.FreePort(t))
	r = mapping(t, env.socket, "add", "far", local+":10.1.2.3:8080")
	if r.Code == 0 || !strings.Contains(r.Stderr, "denied") {
		t.Fatalf("a destination outside the policy was not denied (exit %d):\n%s%s", r.Code, r.Stdout, r.Stderr)
	}
	if err := harness.TryWaitPort(local, 500*time.Millisecond); err == nil {
		t.Fatal("a denied forward mapping left its local port open")
	}
	if out := mustMapping(t, env.socket, "list"); strings.Contains(out, "low") || strings.Contains(out, "far") {
		t.Fatalf("a denied mapping is listed:\n%s", out)
	}
}

// Every add, denial and remove is a line of the audit file, naming the identity.
func TestExtMappingsAuditFile(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	env := startMappings(t, loopbackPolicy)
	echo := harness.StartEcho(t)
	bind := fmt.Sprintf("127.0.0.1:%d", harness.FreePort(t))
	mustMapping(t, env.socket, "add", "web", "R:"+bind+":"+echo)
	mapping(t, env.socket, "add", "low", "R:127.0.0.1:80:127.0.0.1:3000")
	mustMapping(t, env.socket, "remove", "web")

	var got []map[string]any
	deadline := time.Now().Add(identityWait)
	for {
		got = readAudit(t, env.audit)
		if len(got) >= 3 || time.Now().After(deadline) {
			break
		}
		time.Sleep(50 * time.Millisecond)
	}
	find := func(op, id, result string) bool {
		for _, e := range got {
			if e["op"] == op && e["id"] == id && e["result"] == result && e["identity"] == "alice" {
				return true
			}
		}
		return false
	}
	if !find("add", "web", "ok") || !find("add", "low", "denied") || !find("remove", "web", "ok") {
		t.Fatalf("the audit file lacks an expected event:\n%v", got)
	}
}

func readAudit(t *testing.T, path string) []map[string]any {
	t.Helper()
	f, err := os.Open(path)
	if err != nil {
		return nil
	}
	defer f.Close()
	var events []map[string]any
	sc := bufio.NewScanner(f)
	for sc.Scan() {
		var e map[string]any
		if err := json.Unmarshal(sc.Bytes(), &e); err != nil {
			t.Fatalf("audit line %q: %v", sc.Text(), err)
		}
		events = append(events, e)
	}
	return events
}

// A password user is not offered mappings: the operation names why, and its tunnels work.
func TestExtMappingsPasswordUserRefused(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	srv, _ := identityServer(t, map[string]harness.Identity{}, "--extension-domain", ext.Domain,
		"--authfile", harness.WriteAuthFile(t, "bob", "pass-b", ""))
	socket := filepath.Join(t.TempDir(), "control.sock")
	remote, local := echoRemote(t)
	harness.StartClient(t, srv.Via(harness.Extended("rust", "--auth", "bob:pass-b", "--control", socket)...), remote)
	harness.AssertRoundTrip(t, local)
	r := mapping(t, socket, "add", "web", "R:127.0.0.1:20080:127.0.0.1:3000")
	if r.Code == 0 || !strings.Contains(r.Stderr, "did not agree to mappings") {
		t.Fatalf("a password user was not told mappings are off (exit %d):\n%s%s", r.Code, r.Stdout, r.Stderr)
	}
}

// A chisel-rs client against Go chisel: every mapping operation fails as not negotiated, the
// static remote works, and Go sees nothing of mappings.
func TestExtMappingsFallbackToAGoServer(t *testing.T) {
	harness.RequireCombo(t, "rust", "go")
	srv := harness.StartServer(t, "-v")
	socket := filepath.Join(t.TempDir(), "control.sock")
	remote, local := echoRemote(t)
	harness.StartClient(t, srv.Via(harness.Extended("rust", "--control", socket)...), remote)
	harness.AssertRoundTrip(t, local)
	for _, args := range [][]string{
		{"add", "web", "R:127.0.0.1:20080:127.0.0.1:3000"},
		{"add", "--replace", "web", "R:127.0.0.1:20080:127.0.0.1:3000"},
		{"remove", "web"},
	} {
		r := mapping(t, socket, args...)
		if r.Code == 0 || !strings.Contains(r.Stderr, "not negotiated") {
			t.Fatalf("%v: exit %d, want not negotiated:\n%s%s", args, r.Code, r.Stdout, r.Stderr)
		}
	}
	harness.AssertRoundTrip(t, local)
	if strings.Contains(srv.Logs(), "mapping") {
		t.Fatalf("Go chisel saw mapping traffic:\n%s", srv.Logs())
	}
}

// Go chisel's client against a chisel-rs server with mappings policies: its static remote
// works and the server never opens a mappings session for it.
func TestExtMappingsFallbackFromAGoClient(t *testing.T) {
	harness.RequireCombo(t, "go", "rust")
	key := harness.NewClientKey(t)
	srv, _ := identityServer(t, map[string]harness.Identity{
		"alice": {Keys: []string{key.Public}, Mappings: loopbackPolicy},
	}, "--extension-domain", ext.Domain, "-v", "--authfile", harness.WriteAuthFile(t, "bob", "pass-b", ""))
	remote, local := echoRemote(t)
	harness.StartClient(t, srv.Via("--auth", "bob:pass-b"), remote)
	harness.AssertRoundTrip(t, local)
	if strings.Contains(srv.Logs(), "mapping") {
		t.Fatalf("the server logged mapping activity for a Go client:\n%s", srv.Logs())
	}
}
