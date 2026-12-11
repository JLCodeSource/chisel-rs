package ext_test

// The reverse VPN end to end (decision 0013): a client offers a network, the server's proxies
// reach it, and a client's CLI is told what the server decided. Real binaries over the real
// websocket transport. Loopback stands for the offered network: 127.0.0.1/32 is the one
// service host the client can dial (127.0.0.2 does not exist on macOS).

import (
	"bufio"
	"fmt"
	"io"
	"net"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/ext"
	"github.com/jpillora/chisel/conformance/harness"
)

// reverseServer starts a chisel-rs server with the VPN, offers, and SOCKS5 and HTTP proxies
// (their addresses) into offers; each identity may offer the loopback host. Alice and bob both
// may, so a second offer of it overlaps.
func reverseServer(t *testing.T, keys map[string]harness.ClientKey) (srv *harness.Server, socks, httpProxy string) {
	t.Helper()
	ids := map[string]harness.Identity{}
	for name, key := range keys {
		ids[name] = harness.Identity{
			Keys: []string{key.Public}, Remotes: []string{"*"},
			VPN: &harness.VPNPolicy{Offer: []harness.OfferRule{{To: "127.0.0.1/32"}}},
		}
	}
	socks = fmt.Sprintf("127.0.0.1:%d", harness.FreePort(t))
	httpProxy = fmt.Sprintf("127.0.0.1:%d", harness.FreePort(t))
	srv, _ = identityServer(t, ids, "--extension-domain", ext.Domain, "--vpn", "--vpn-offer",
		"--vpn-offer-socks", socks, "--vpn-offer-http", httpProxy, "--vpn-offer-local", "127.0.0.1/32")
	return srv, socks, httpProxy
}

// offerClient spawns a client of srv, as key, that offers 127.0.0.1/32 and asks for nothing else.
func offerClient(t *testing.T, srv *harness.Server, key harness.ClientKey) *harness.Proc {
	t.Helper()
	return harness.SpawnClient(t, withKey(srv, key, "--vpn-offer", "127.0.0.1/32"))
}

// A service behind the client, reached through the server's SOCKS5 proxy, and through its HTTP
// CONNECT proxy.
func TestExtVpnReverseServerProxiesReachTheClientsNetwork(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	key := harness.NewClientKey(t)
	srv, socks, httpProxy := reverseServer(t, map[string]harness.ClientKey{"alice": key})
	c := offerClient(t, srv, key)
	c.WaitLog(t, "VPN: offer 127.0.0.1/32 accepted", vpnWait)
	echo := harness.StartEcho(t)

	conn, err := harness.SocksConnect(socks, echo)
	if err != nil {
		t.Fatalf("SOCKS5 CONNECT to %s: %v\n%s", echo, err, srv.Logs())
	}
	defer conn.Close()
	roundTrip(t, conn)

	hc, err := net.DialTimeout("tcp", httpProxy, 5*time.Second)
	if err != nil {
		t.Fatal(err)
	}
	defer hc.Close()
	hc.SetDeadline(time.Now().Add(10 * time.Second))
	fmt.Fprintf(hc, "CONNECT %s HTTP/1.1\r\nHost: %s\r\n\r\n", echo, echo)
	r := bufio.NewReader(hc)
	resp, err := http.ReadResponse(r, nil)
	if err != nil || resp.StatusCode != 200 {
		t.Fatalf("CONNECT: %v %v\n%s", resp, err, srv.Logs())
	}
	roundTrip(t, struct {
		io.Reader
		io.Writer
	}{r, hc})
}

// roundTrip writes a line and expects it echoed.
func roundTrip(t *testing.T, c io.ReadWriter) {
	t.Helper()
	if _, err := io.WriteString(c, "reverse\n"); err != nil {
		t.Fatal(err)
	}
	line, err := bufio.NewReader(c).ReadString('\n')
	if err != nil || line != "reverse\n" {
		t.Fatalf("echo: %q, %v", line, err)
	}
}

// A second client that offers a range another identity owns is refused with overlap, says so
// on its stderr, and (offering nothing else) exits non-zero; the first keeps its offer.
func TestExtVpnReverseOverlapIsReportedAndExitsNonZero(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	alice, bob := harness.NewClientKey(t), harness.NewClientKey(t)
	srv, _, _ := reverseServer(t, map[string]harness.ClientKey{"alice": alice, "bob": bob})
	first := offerClient(t, srv, alice)
	first.WaitLog(t, "VPN: offer 127.0.0.1/32 accepted", vpnWait)
	second := offerClient(t, srv, bob)
	if code := second.WaitExit(t, 20*time.Second); code == 0 {
		t.Fatalf("the second client exited 0:\n%s", second.Logs())
	}
	if !strings.Contains(second.Logs(), "server refused offer 127.0.0.1/32: overlap") {
		t.Fatalf("no overlap report:\n%s", second.Logs())
	}
	if first.Exited() {
		t.Fatalf("the first client stopped:\n%s", first.Logs())
	}
}

// Against Go chisel, --vpn-offer fails with the named error and the client, which asked for
// nothing else, exits non-zero.
func TestExtVpnReverseFallbackGoServer(t *testing.T) {
	harness.RequireCombo(t, "rust", "go")
	srv := harness.StartServer(t)
	c := harness.SpawnClient(t, srv.Via(harness.Extended("rust", "--extension-domain", ext.Domain, "--vpn-offer", "127.0.0.1/32")...))
	if code := c.WaitExit(t, 20*time.Second); code == 0 {
		t.Fatalf("exit 0:\n%s", c.Logs())
	}
	if !strings.Contains(c.Logs(), "server did not negotiate the vpn-offer extension") {
		t.Fatalf("no named error:\n%s", c.Logs())
	}
}

// namesServer is reverseServer where alice may claim home.lan for her offer of the loopback host.
func namesServer(t *testing.T, key harness.ClientKey) (srv *harness.Server, socks string) {
	t.Helper()
	ids := map[string]harness.Identity{"alice": {
		Keys: []string{key.Public}, Remotes: []string{"*"},
		VPN: &harness.VPNPolicy{Offer: []harness.OfferRule{{To: "127.0.0.1/32", Domains: []string{"home.lan"}}}},
	}}
	socks = fmt.Sprintf("127.0.0.1:%d", harness.FreePort(t))
	srv, _ = identityServer(t, ids, "--extension-domain", ext.Domain, "--vpn", "--vpn-offer",
		"--vpn-offer-socks", socks, "--vpn-offer-local", "127.0.0.1/32")
	return srv, socks
}

// 0013 §15: a SOCKS5 name under the offered suffix is handed to the owner, which resolves it
// (here it cannot, so the flow fails after being routed); a name no offer answers for is
// refused at the proxy as an unsupported address type, and nothing is resolved on the server.
func TestExtVpnReverseNamesGoToTheOwnerOfTheOffer(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	key := harness.NewClientKey(t)
	srv, socks := namesServer(t, key)
	c := harness.SpawnClient(t, withKey(srv, key, "--vpn-offer", "127.0.0.1/32+home.lan"))
	c.WaitLog(t, "VPN: offer 127.0.0.1/32+home.lan accepted", vpnWait)

	_, err := harness.SocksConnect(socks, "example.org:80")
	if err == nil || !strings.Contains(err.Error(), "reply code 8") {
		t.Fatalf("a name no offer answers for: %v, want reply code 8\n%s", err, srv.Logs())
	}
	_, err = harness.SocksConnect(socks, "nas.home.lan:80")
	if err == nil || strings.Contains(err.Error(), "reply code 8") {
		t.Fatalf("a name under home.lan: %v, want a failure after it reached the owner\n%s", err, srv.Logs())
	}
	if !strings.Contains(c.Logs(), "nas.home.lan") {
		t.Fatalf("the owner never saw the name:\n%s", c.Logs())
	}
}

// A suffix the identity may not claim is refused with its own code, and the network is still
// accepted without names.
func TestExtVpnReverseASuffixOutsideTheRuleIsRefusedAndTheNetworkStays(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	key := harness.NewClientKey(t)
	srv, _ := namesServer(t, key)
	c := harness.SpawnClient(t, withKey(srv, key, "--vpn-offer", "127.0.0.1/32+other.lan"))
	c.WaitLog(t, "domain-not-authorised", vpnWait)
	c.WaitLog(t, "VPN: offer 127.0.0.1/32 accepted", vpnWait)
}

// 0013 §17: two sites with the same LAN (loopback stands for it) are both reached, each under
// its own virtual range, and each client dials its real address.
func TestExtVpnReverseTwoSitesWithTheSameLanAreBothReached(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	alice, bob := harness.NewClientKey(t), harness.NewClientKey(t)
	rules := func(key harness.ClientKey, virtual string) harness.Identity {
		return harness.Identity{
			Keys: []string{key.Public}, Remotes: []string{"*"},
			VPN: &harness.VPNPolicy{Offer: []harness.OfferRule{{To: virtual}}},
		}
	}
	socks := fmt.Sprintf("127.0.0.1:%d", harness.FreePort(t))
	srv, _ := identityServer(t, map[string]harness.Identity{
		"alice": rules(alice, "10.201.1.1/32"),
		"bob":   rules(bob, "10.201.2.1/32"),
	}, "--extension-domain", ext.Domain, "--vpn", "--vpn-offer",
		"--vpn-offer-socks", socks, "--vpn-offer-local", "10.201.0.0/16")

	sites := map[string]string{"10.201.1.1": "alice", "10.201.2.1": "bob"}
	keys := map[string]harness.ClientKey{"alice": alice, "bob": bob}
	for virtual, name := range sites {
		spec := "127.0.0.1/32=" + virtual + "/32"
		c := harness.SpawnClient(t, withKey(srv, keys[name], "--vpn-offer", spec))
		c.WaitLog(t, "VPN: offer "+spec+" accepted", vpnWait)
		sites[virtual] = spec
	}
	for virtual := range sites {
		_, port, err := net.SplitHostPort(harness.StartEcho(t))
		if err != nil {
			t.Fatal(err)
		}
		conn, err := harness.SocksConnect(socks, net.JoinHostPort(virtual, port))
		if err != nil {
			t.Fatalf("SOCKS5 CONNECT to %s: %v\n%s", virtual, err, srv.Logs())
		}
		roundTrip(t, conn)
		conn.Close()
	}
}
