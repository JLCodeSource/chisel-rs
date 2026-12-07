package e2e

// Ping through the VPN's packet channel, in the containers (decision 0007 §4, crs-33o6): the
// client gets a TUN device (`probe with-tun` opens it and passes it down as descriptor 3,
// `--vpn-tun-fd 3`), the test applies the address the server granted and a route to the
// destination, and `probe ping` sends ICMP echo requests through it. The client's container
// reaches no other network of its own, so an answer can only have come through the server.
//
// A refusal is told from a destination that is merely silent by the server's closing counts
// (`packet channel closed (sent N, received N, dropped N)`): a policy drop is counted as
// dropped and never sent, where an echo that left and found no answer is counted as sent.

import (
	"fmt"
	"regexp"
	"strings"
	"testing"
)

const tunDevice = "tun0"

var grantedAddress = regexp.MustCompile(`VPN: addresses ([0-9.]+)`)

// sameNetwork is the address of container svc that is on the same /24 as addr.
func sameNetwork(t *testing.T, svc, addr string) string {
	t.Helper()
	prefix := addr[:strings.LastIndex(addr, ".")+1]
	for _, a := range ipsOf(t, svc) {
		if strings.HasPrefix(a, prefix) {
			return a
		}
	}
	t.Fatalf("%s has no address on %s0/24", svc, prefix)
	return ""
}

// tunClient starts a client in the client's container on the TUN device, against the server
// on gw (which identitiesServer or identityServer started), waits for the grant, brings the
// device up with the granted address and the MTU, and routes each of dsts through it.
func tunClient(t *testing.T, name string, dsts ...string) {
	t.Helper()
	process(t, "client", name, "probe with-tun "+tunDevice+" -- "+
		rust("--identity /tmp/id_ed25519 --vpn-tun-fd 3 gw:8081"))
	waitLog(t, "client", name, "VPN: routes")
	log, _ := run("client", "cat", "/tmp/"+name+".log")
	m := grantedAddress.FindStringSubmatch(log)
	if m == nil {
		t.Fatalf("the client was granted no IPv4 address:\n%s", log)
	}
	must(t, "client", "ip", "link", "set", "dev", tunDevice, "mtu", "1400", "up")
	must(t, "client", "ip", "addr", "add", m[1]+"/32", "dev", tunDevice)
	for _, d := range dsts {
		must(t, "client", "ip", "route", "add", d+"/32", "dev", tunDevice)
	}
}

// pings sends n echo requests to addr from the client's container, one every `every`, and
// reports whether one was answered.
func pings(t *testing.T, addr string, n int) bool {
	t.Helper()
	out, err := run("client", "probe", "ping", "-n", fmt.Sprint(n), "-every", "500ms", addr)
	t.Logf("ping %s: %v %s", addr, err, strings.TrimSpace(out))
	return err == nil
}

// stopClient ends the client `name` and waits until it is gone, so the server closes its
// packet channel and logs the counts.
func stopClient(t *testing.T, name string) {
	t.Helper()
	must(t, "client", "sh", "-c", "p=$(cat /tmp/"+name+".pid); kill $p; "+
		"for i in $(seq 100); do kill -0 $p 2>/dev/null || exit 0; sleep 0.05; done; exit 1")
}

// A ping to an allowed address on another network is answered: the client's only way to
// target-c is the VPN, so the reply came through the packet channel and the server's ICMP
// socket. Before the TUN is routed there is no answer, and the server's counts show the echoes
// sent and answered.
func TestVpnTunPingReachesAnAllowedAddressInAnotherNetwork(t *testing.T) {
	c := ip(t, "target-c")
	identityServer(t, "gw", "vpnserver", "--vpn -v", map[string]any{
		"remotes": []string{"*"}, "vpn": map[string]any{"allow": []string{c + "/32"}}})
	if pings(t, c, 2) {
		t.Fatalf("the client reached %s with no VPN", c)
	}
	tunClient(t, "vpnclient", c)
	if !pings(t, c, 4) {
		t.Fatalf("no answer to a ping of %s through the VPN", c)
	}
	stopClient(t, "vpnclient")
	waitLog(t, "gw", "vpnserver", "dropped 0)")
}

// A ping to an address outside the identity's allow is dropped by the policy: it gets no
// answer though the address answers (the gateway's own address on the internal network does
// reply to a ping from the gateway), and the server counts the echoes as dropped and sends none.
func TestVpnTunPingOutsideTheAllowIsDropped(t *testing.T) {
	c := ip(t, "target-c")
	other := sameNetwork(t, "gw", c)
	identityServer(t, "gw", "vpnserver", "--vpn -v", map[string]any{
		"remotes": []string{"*"}, "vpn": map[string]any{"allow": []string{c + "/32"}}})
	tunClient(t, "vpnclient", c, other)
	if !pings(t, c, 4) {
		t.Fatalf("no answer to a ping of the allowed %s", c)
	}
	if pings(t, other, 3) {
		t.Fatalf("a ping of %s, outside the allow, was answered", other)
	}
	stopClient(t, "vpnclient")
	waitLog(t, "gw", "vpnserver", "dropped 3)")
}

// A ping into a prefix another client offers is refused, not sent out through the server's own
// network (decision 0013 §8, crs-ibks): target-a's address is lab's offer, the client's `allow`
// covers it, and the echoes are counted as dropped with none sent.
func TestVpnTunPingIntoAnOfferedPrefixIsRefused(t *testing.T) {
	a := ip(t, "target-a")
	reverseVPN(t, map[string]user{"bob": {"client", map[string]any{
		"remotes": []string{"*"},
		"vpn":     map[string]any{"allow": []string{a + "/32"}},
	}}})
	tunClient(t, "bobclient", a)
	if pings(t, a, 3) {
		t.Fatalf("a ping of the offered %s was answered", a)
	}
	stopClient(t, "bobclient")
	waitLog(t, "gw", "revserver", "sent 0, received 0, dropped 3)")
}
