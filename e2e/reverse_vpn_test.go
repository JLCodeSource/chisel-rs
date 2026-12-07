package e2e

// The reverse-VPN scenarios (decision 0013, crs-9hr6.3): a client offers a network the server
// cannot reach, and apps on the server's side and other VPN clients reach it through the
// server. The offered network is target-a's address on transit-a: `lab`, a client running on
// hop1 (which is on transit-a), offers it to a server on gw (edge and internal), which has no
// way to transit-a of its own. Each test asserts the refusals as well as the successes, and
// names the refusal: a SOCKS5 reply of 2 is a policy (the server's, the client's offer or a
// reach rule), 3 is a destination in no offer, and 4 is an offer whose owner is away.

import (
	"fmt"
	"strings"
	"testing"
	"time"
)

const (
	// The server's proxies into the offered networks, on gw's loopback.
	offerSocks = "127.0.0.1:1090"
	offerHTTP  = "127.0.0.1:1091"

	socksHostUnreachable = 4 // the offer's owner is away
)

// reverseVPN starts a server on gw that accepts offers, serves the offer proxies and lets them
// (`@local`) reach target-a, with the identities `lab` (on hop1, which may offer target-a's
// address) and `users`; `lab` offers target-a's ports 7000 and 7001, TCP and UDP. It returns
// target-a's address once the offer is accepted.
func reverseVPN(t *testing.T, users map[string]user) string {
	t.Helper()
	a := ip(t, "target-a")
	users["lab"] = user{"hop1", map[string]any{
		"remotes": []string{"*"},
		"vpn":     map[string]any{"offer": []map[string]any{{"to": a + "/32"}}},
	}}
	identitiesServer(t, "gw", "revserver", "-v --vpn --vpn-offer --vpn-offer-socks "+offerSocks+
		" --vpn-offer-http "+offerHTTP+" --vpn-offer-local "+a+"/32", users)
	process(t, "hop1", "labclient", rust("--identity /tmp/id_ed25519 --vpn-offer "+a+"/32:7000-7001 gw:8081"))
	waitLog(t, "hop1", "labclient", "accepted")
	return a
}

// stopLab ends lab's client and waits until it is gone.
func stopLab(t *testing.T) {
	t.Helper()
	must(t, "hop1", "sh", "-c", "p=$(cat /tmp/labclient.pid); kill $p; "+
		"for i in $(seq 100); do kill -0 $p 2>/dev/null || exit 0; sleep 0.05; done; exit 1")
}

// An app on the server's side reaches the client's offered network through the server's SOCKS5
// and HTTP proxies, though neither it nor the server can reach that network; what is outside
// the offer fails at once and is never sent to the server's own network, which would reach it;
// and an offer whose owner is away fails at once too.
func TestReverseVpnServerSideAppReachesTheClientsNetwork(t *testing.T) {
	// The negative control: gw has no way to target-a, nor does the app have one but the proxy.
	a := ip(t, "target-a")
	if out, err := run("gw", "probe", "tcp", "-wait", "1s", "-expect", "target-a", a+":7000"); err == nil {
		t.Fatalf("gw reached target-a directly:\n%s", out)
	}
	reverseVPN(t, map[string]user{})
	must(t, "gw", "probe", "socks-tcp", "-expect", "target-a", offerSocks, a+":7000")
	must(t, "gw", "probe", "http-connect", "-expect", "target-a", offerHTTP, a+":7000")

	// Outside the offer: target-c is on gw's own internal network, so an egress fallback would
	// reach it. It is answered network unreachable (SOCKS5) and bad gateway (HTTP) at once.
	c := ip(t, "target-c")
	socksRefusesFrom(t, "gw", offerSocks, socksUnreachable, c+":7000")
	out, err := run("gw", "probe", "http-connect", "-wait", "1s", offerHTTP, c+":7000")
	if err == nil || !strings.Contains(out, "proxy answered 502") {
		t.Errorf("the HTTP proxy's answer for %s is not 502 (%v):\n%s", c, err, out)
	}
	// Inside the offer, a port the client does not offer is refused by the client's own list.
	socksRefusesFrom(t, "gw", offerSocks, socksDenied, a+":7002")

	// The owner leaves: its flows fail at once, as host unreachable, and never egress.
	stopLab(t)
	deadline := time.Now().Add(10 * time.Second)
	for {
		out, err := run("gw", "probe", "socks-tcp", "-wait", "1s", offerSocks, a+":7000")
		if err != nil && strings.Contains(out, fmt.Sprintf("socks reply code %d", socksHostUnreachable)) {
			break
		}
		if time.Now().After(deadline) {
			t.Fatalf("the offer of an absent client is not host unreachable (%v):\n%s", err, out)
		}
		time.Sleep(200 * time.Millisecond)
	}
}

// Another VPN client reaches the offered network through the server, the hub, under a `reach`
// rule that names the offerer: the rule's port and protocol are all it gets. The offer wins
// over the client's own `allow`, which covers the offered address: a flow the rule does not
// cover is refused by the policy, not retried through the server's network.
func TestReverseVpnHubRoutesBetweenClientsUnderAReachRule(t *testing.T) {
	a := ip(t, "target-a")
	a32 := a + "/32"
	reverseVPN(t, map[string]user{"bob": {"client", map[string]any{
		"remotes": []string{"*"},
		"vpn": map[string]any{
			"allow": []string{a32},
			"reach": []map[string]any{{"from": "lab", "to": a32, "ports": "7000", "proto": "tcp"}},
		},
	}}})
	process(t, "client", "bob", rust("--identity /tmp/id_ed25519 --vpn-socks "+vpnSocksAddr+" gw:8081"))
	waitLog(t, "client", "bob", "VPN: routes")

	if out, err := run("client", "probe", "tcp", "-wait", "1s", "-expect", "target-a", a+":7000"); err == nil {
		t.Errorf("the client reached target-a directly:\n%s", out)
	}
	socksAnswers(t, "tcp", "target-a", a+":7000")
	waitLog(t, "gw", "revserver", "via lab")
	// The same address, another port and another protocol: allowed by bob's `allow`, but the
	// offer owns the address and the reach rule does not cover them.
	socksRefuses(t, socksDenied, a+":7001")
	if out, err := run("client", "probe", "socks-udp", "-wait", "2s", "-expect", "target-a", vpnSocksAddr, a+":7001"); err == nil {
		t.Errorf("a datagram reached target-a though no reach rule covers UDP:\n%s", out)
	}
	// Outside the routes, so outside the offer and `allow`.
	socksRefuses(t, socksUnreachable, ip(t, "target-c")+":7000")
}

// A second client that offers a range another identity owns is refused with overlap, which its
// CLI reports and exits non-zero for, and the first client's offer keeps working.
func TestReverseVpnOverlapIsReportedToTheCLI(t *testing.T) {
	a := ip(t, "target-a")
	a32 := a + "/32"
	a = reverseVPN(t, map[string]user{"lab2": {"client", map[string]any{
		"remotes": []string{"*"},
		"vpn":     map[string]any{"offer": []map[string]any{{"to": a32}}},
	}}})
	process(t, "client", "lab2client", rust("--identity /tmp/id_ed25519 --vpn-offer "+a32+" gw:8081"))
	waitLog(t, "client", "lab2client", "overlap")
	log, _ := run("client", "cat", "/tmp/lab2client.log")
	if !strings.Contains(log, "server refused offer "+a32) {
		t.Errorf("the CLI does not name the refused offer:\n%s", log)
	}
	must(t, "gw", "probe", "socks-tcp", "-expect", "target-a", offerSocks, a+":7000")
}
