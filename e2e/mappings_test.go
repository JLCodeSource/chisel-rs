package e2e

// The dynamic-mapping scenarios (decision 0011, crs-zktz): a client on the edge with --control
// adds and removes mappings at run time through `chisel mapping`, against a server on gw whose
// identities file gives the client's key a mappings policy. Each test asserts the refusals as
// well as the successes, and names the refusal's code.

import (
	"encoding/json"
	"strings"
	"testing"
	"time"
)

const (
	controlSock = "/tmp/control.sock"
	mapLocal1   = "127.0.0.1:9101"
	mapLocal2   = "127.0.0.1:9102"
)

// mappingsEnv starts a chisel-rs server on svc (port 8081) whose identity alice has the
// mappings policy, and a client on the edge with --control and no static remote, that reaches
// it with `via`. It returns once the client is connected.
func mappingsEnv(t *testing.T, svc, via string, policy map[string]any) {
	t.Helper()
	private, public := newKey(t)
	ids, _ := json.Marshal(map[string]any{"alice": map[string]any{
		"keys": []string{public}, "mappings": policy,
	}})
	put(t, "client", "/tmp/id_ed25519", private)
	put(t, svc, "/tmp/identities.json", string(ids))
	process(t, svc, "mapserver", "chisel-rs server --port 8081 --extended --extension-domain "+domain+
		" --identities /tmp/identities.json --mappings-audit /tmp/audit.jsonl")
	waitLog(t, svc, "mapserver", "Listening")
	process(t, "client", "mapclient", rust("--identity /tmp/id_ed25519 --control "+controlSock+" "+via))
	waitLog(t, "client", "mapclient", "Connected")
}

// ipNextTo is the address of container svc on the network that container peer is on (the
// same /24, as compose gives each network).
func ipNextTo(t *testing.T, svc, peer string) string {
	t.Helper()
	subnet := func(a string) string { return a[:strings.LastIndex(a, ".")] }
	for _, a := range ipsOf(t, svc) {
		for _, p := range ipsOf(t, peer) {
			if subnet(a) == subnet(p) {
				return a
			}
		}
	}
	t.Fatalf("%s and %s share no network", svc, peer)
	return ""
}

// mapping runs `chisel mapping` in the client's container, returning its output and error.
func mapping(args ...string) (string, error) {
	return run("client", append([]string{"chisel-rs", "mapping", "--control", controlSock}, args...)...)
}

// mustMapping is mapping, failing the test on an error.
func mustMapping(t *testing.T, args ...string) string {
	t.Helper()
	return must(t, "client", append([]string{"chisel-rs", "mapping", "--control", controlSock}, args...)...)
}

// refused checks that `chisel mapping args` exits non-zero with the refusal code (as the CLI
// prints it, dashes as spaces) in its output.
func refused(t *testing.T, code string, args ...string) {
	t.Helper()
	out, err := mapping(args...)
	if err == nil {
		t.Errorf("chisel mapping %s succeeded, and must be refused (%s):\n%s", strings.Join(args, " "), code, out)
	} else if !strings.Contains(out, code+":") {
		t.Errorf("chisel mapping %s: the refusal is not %q:\n%s", strings.Join(args, " "), code, out)
	}
}

// gone checks that nothing listens (TCP) on addr in the client's container any more.
func gone(t *testing.T, addr string) {
	t.Helper()
	var out string
	var err error
	for deadline := time.Now().Add(3 * time.Second); time.Now().Before(deadline); time.Sleep(100 * time.Millisecond) {
		if out, err = run("client", "probe", "tcp", "-wait", "500ms", addr); err != nil {
			return
		}
	}
	t.Errorf("%s still answers after the mapping was removed:\n%s", addr, out)
}

// policyFor lets alice forward to target-c's TCP 7000 and UDP 7001, and bind reverse
// mappings on gw's internal address, ports 9000 and up.
func policyFor(t *testing.T, c, bind string) map[string]any {
	return map[string]any{
		"max": 8,
		"forward": []map[string]any{
			{"to": c + "/32", "ports": "7000-7001"},
		},
		"reverse": []map[string]any{{"bind": bind, "ports": "9000-9999"}},
	}
}

// Forward mappings added at run time reach the internal target-c, which the client cannot
// reach by itself, over TCP and UDP; after remove the local port is gone.
func TestMappingsForwardTCPAndUDPToAnInternalTarget(t *testing.T) {
	c := ip(t, "target-c")
	mappingsEnv(t, "gw", "gw:8081", policyFor(t, c, ipNextTo(t, "gw", "target-c")))
	mustMapping(t, "add", "web", mapLocal1+":"+c+":7000")
	mustMapping(t, "add", "dns", mapLocal2+":"+c+":7001/udp")
	echoes(t, "tcp", "client", "target-c", mapLocal1)
	echoes(t, "udp", "client", "target-c", mapLocal2)
	list := mustMapping(t, "list")
	for _, id := range []string{"web", "dns"} {
		if !strings.Contains(list, id) || !strings.Contains(list, "active") {
			t.Errorf("list does not show %s as active:\n%s", id, list)
		}
	}
	mustMapping(t, "remove", "web")
	gone(t, mapLocal1)
	echoes(t, "udp", "client", "target-c", mapLocal2) // the other mapping is untouched
	if list := mustMapping(t, "list"); strings.Contains(list, "web") {
		t.Errorf("list still shows web:\n%s", list)
	}
}

// A reverse mapping binds on the gateway's internal address and reaches the client's own
// service: target-c, on the internal network only, gets to the edge client through it.
func TestMappingsReverseReachesTheClientFromTheInternalNetwork(t *testing.T) {
	process(t, "client", "echo", "probe serve client-local")
	gw := ipNextTo(t, "gw", "target-c")
	mappingsEnv(t, "gw", "gw:8081", policyFor(t, ip(t, "target-c"), gw))
	mustMapping(t, "add", "back", "R:"+gw+":9201:127.0.0.1:7000")
	mustMapping(t, "add", "backudp", "R:"+gw+":9202:127.0.0.1:7001/udp")
	echoes(t, "tcp", "target-c", "client-local", gw+":9201")
	echoes(t, "udp", "target-c", "client-local", gw+":9202")
	mustMapping(t, "remove", "back")
	if out, err := run("target-c", "probe", "tcp", "-wait", "500ms", gw+":9201"); err == nil {
		t.Errorf("the reverse bind still answers after remove:\n%s", out)
	}
	echoes(t, "udp", "target-c", "client-local", gw+":9202")
}

// The server's policy refuses what it does not list, with the code the CLI prints: another
// destination (target-a) and another port of the allowed one (denied), a bind address or a
// port outside the policy (denied), an id in use (duplicate), an id that is not there
// (not found) and a mapping past `max` (limit). None of them opens anything.
func TestMappingsPolicyRefusals(t *testing.T) {
	c := ip(t, "target-c")
	gw := ipNextTo(t, "gw", "target-c")
	policy := policyFor(t, c, gw)
	policy["max"] = 2
	mappingsEnv(t, "gw", "gw:8081", policy)
	refused(t, "denied", "add", "other", mapLocal1+":"+ip(t, "target-a")+":7000")
	refused(t, "denied", "add", "port", mapLocal1+":"+c+":8000")
	refused(t, "denied", "add", "low", "R:"+gw+":99:127.0.0.1:7000")
	refused(t, "denied", "add", "elsewhere", "R:"+ip(t, "client")+":9301:127.0.0.1:7000")
	gone(t, mapLocal1)
	mustMapping(t, "add", "one", mapLocal1+":"+c+":7000")
	refused(t, "duplicate", "add", "one", mapLocal2+":"+c+":7000")
	refused(t, "not found", "remove", "nobody")
	mustMapping(t, "add", "two", mapLocal2+":"+c+":7001/udp")
	refused(t, "limit", "add", "three", "127.0.0.1:9103:"+c+":7000")
	// What was allowed still works after the refusals.
	echoes(t, "tcp", "client", "target-c", mapLocal1)
	// replace changes a mapping in place.
	mustMapping(t, "add", "--replace", "one", mapLocal1+":"+c+":7001/udp")
}

// A client two hops from the server adds mappings to the last hop's internal network, through
// a --chain (decision 0012), under that server's policy.
func TestMappingsThroughAChainOfHops(t *testing.T) {
	c := ip(t, "target-c")
	mappingsEnv(t, "hop3", "--chain http://hop1:8080,http://hop2:8080 http://hop3:8081",
		policyFor(t, c, ipNextTo(t, "hop3", "target-c")))
	mustMapping(t, "add", "web", mapLocal1+":"+c+":7000")
	echoes(t, "tcp", "client", "target-c", mapLocal1)
	refused(t, "denied", "add", "a", mapLocal2+":"+ip(t, "target-a")+":7000")
}
