package ext_test

// One-command chains (decision 0012): a chisel-rs client with --extended --chain reaches its
// server through jump hops, each next hop's session carried inside a `chisel` channel of the
// one before. Every server is a plain chisel server, so these tests run with Go servers
// (rust-go, the wire-compatibility proof) and chisel-rs ones (rust-rust) alike. They mirror
// the phase 1 chains of conformance/chain_test.go, one command instead of one client per hop.

import (
	"encoding/json"
	"fmt"
	"io"
	"net"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// connected is the last hop's connected line; a jump hop's reads "client: hop#k(…): Connected".
const connected = "client: Connected"

// chainVia returns last with its clients reaching it through chain (a --chain value), with
// flags added.
func chainVia(last *harness.Server, chain string, flags ...string) *harness.Server {
	return last.Via(harness.Extended("rust", append([]string{"--chain", chain}, flags...)...)...)
}

// startChain spawns a chain client of last and waits until the last hop is connected.
func startChain(t *testing.T, last *harness.Server, env []string, remotes ...string) *harness.Proc {
	t.Helper()
	c := harness.SpawnClientEnv(t, last, env, remotes...)
	c.WaitLog(t, connected, 15*time.Second)
	return c
}

// hops joins the servers' addresses into a --chain list.
func hops(servers ...*harness.Server) string {
	addrs := make([]string, len(servers))
	for i, s := range servers {
		addrs[i] = s.Addr()
	}
	return strings.Join(addrs, ",")
}

// echoRemote is a forward remote from a free local port to a new echo server, and that port's
// address.
func echoRemote(t *testing.T) (remote, local string) {
	t.Helper()
	local = fmt.Sprintf("127.0.0.1:%d", harness.FreePort(t))
	return local + ":" + harness.StartEcho(t), local
}

// chainFile writes a chain file (mode 0600) of hops and returns --chain's @path value.
func chainFile(t *testing.T, hops ...map[string]any) string {
	t.Helper()
	b, err := json.Marshal(map[string]any{"hops": hops})
	if err != nil {
		t.Fatal(err)
	}
	f := filepath.Join(t.TempDir(), "chain.json")
	if err := os.WriteFile(f, b, 0o600); err != nil {
		t.Fatal(err)
	}
	return "@" + f
}

// only is an authfile address pattern matching addr and nothing else (Go's are unanchored
// regular expressions).
func only(addr string) string {
	return "^" + regexp.QuoteMeta(addr) + "$"
}

// waitLine waits until one line of p's output contains every part.
func waitLine(t *testing.T, p *harness.Proc, timeout time.Duration, parts ...string) {
	t.Helper()
	deadline := time.Now().Add(timeout)
	for {
		for _, line := range strings.Split(p.Logs(), "\n") {
			if containsAll(line, parts) {
				return
			}
		}
		if time.Now().After(deadline) {
			t.Fatalf("no line with %q in:\n%s", parts, p.Logs())
		}
		time.Sleep(25 * time.Millisecond)
	}
}

func containsAll(s string, parts []string) bool {
	for _, p := range parts {
		if !strings.Contains(s, p) {
			return false
		}
	}
	return true
}

// udpDoubler is a UDP server that replies with each datagram twice; its address.
func udpDoubler(t *testing.T) string {
	t.Helper()
	c, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1)})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { c.Close() })
	go func() {
		buf := make([]byte, 65535)
		for {
			n, from, err := c.ReadFromUDP(buf)
			if err != nil {
				return
			}
			c.WriteToUDP(append(buf[:n:n], buf[:n]...), from)
		}
	}()
	return c.LocalAddr().String()
}

// assertUDPDoubled sends msg to the client's UDP listener at inbound and expects it doubled.
func assertUDPDoubled(t *testing.T, inbound, msg string) {
	t.Helper()
	conn, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1)})
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	relay, err := net.ResolveUDPAddr("udp4", inbound)
	if err != nil {
		t.Fatal(err)
	}
	got, err := harness.UDPRoundTripRetry(conn, relay, []byte(msg), 5*time.Second, 200*time.Millisecond)
	if err != nil || string(got) != msg+msg {
		t.Fatalf("UDP %q via %s: got %q, %v", msg, inbound, got, err)
	}
}

// Two hops: A carries B's session. A's server sees an ordinary client declaring the jump as a
// stdio remote to B (0012 §2).
func TestExtChainTwoHops(t *testing.T) {
	harness.RequireClient(t, "rust")
	a := harness.StartServer(t)
	b := harness.StartServer(t)
	remote, local := echoRemote(t)
	startChain(t, chainVia(b, hops(a)), nil, remote)
	harness.AssertRoundTrip(t, local)
	a.WaitLog(t, "remotes=stdio:"+b.Addr()+")", 5*time.Second)
}

// Three hops over TCP only: no server needs --socks5, unlike the phase 1 chain.
func TestExtChainThreeHopsTCP(t *testing.T) {
	harness.RequireClient(t, "rust")
	a := harness.StartServer(t)
	b := harness.StartServer(t)
	c := harness.StartServer(t)
	remote, local := echoRemote(t)
	startChain(t, chainVia(c, hops(a, b)), nil, remote)
	harness.AssertRoundTrip(t, local)
	b.WaitLog(t, "remotes=stdio:"+c.Addr()+")", 5*time.Second)
}

// A UDP remote at the end of a two-hop chain: the datagrams leave as UDP at the last server.
func TestExtChainUDPThroughTwoHops(t *testing.T) {
	harness.RequireClient(t, "rust")
	end := udpDoubler(t)
	a := harness.StartServer(t)
	b := harness.StartServer(t)
	inbound := fmt.Sprintf("127.0.0.1:%d", harness.FreePort(t))
	startChain(t, chainVia(b, hops(a)), nil, inbound+":"+end+"/udp")
	assertUDPDoubled(t, inbound, "two")
}

// The same across three hops.
func TestExtChainUDPThroughThreeHops(t *testing.T) {
	harness.RequireClient(t, "rust")
	end := udpDoubler(t)
	a := harness.StartServer(t)
	b := harness.StartServer(t)
	c := harness.StartServer(t)
	inbound := fmt.Sprintf("127.0.0.1:%d", harness.FreePort(t))
	startChain(t, chainVia(c, hops(a, b)), nil, inbound+":"+end+"/udp")
	assertUDPDoubled(t, inbound, "three")
}

// --proxy keeps its meaning with a chain: how this machine reaches the first server (0012 §1).
func TestExtChainBehindAnHTTPProxy(t *testing.T) {
	harness.RequireClient(t, "rust")
	proxy := harness.StartConnectProxy(t)
	a := harness.StartServer(t)
	b := harness.StartServer(t)
	remote, local := echoRemote(t)
	startChain(t, chainVia(b, hops(a), "--proxy", "http://"+proxy.Addr), nil, remote)
	harness.AssertRoundTrip(t, local)
	if proxy.Count() == 0 {
		t.Fatal("the first hop did not go through the HTTP proxy")
	}
}

// A reverse SOCKS remote on the last server, reached through hop 1: a SOCKS client at the last
// server's port gets out on the chain client's side.
func TestExtChainReverseRemoteAtLastHop(t *testing.T) {
	harness.RequireClient(t, "rust")
	echo := harness.StartEcho(t)
	a := harness.StartServer(t)
	b := harness.StartServer(t, "--reverse")
	rsocks := harness.FreePort(t)
	startChain(t, chainVia(b, hops(a)), nil, fmt.Sprintf("R:127.0.0.1:%d:socks", rsocks))
	b.WaitLog(t, fmt.Sprintf("proxy#R:127.0.0.1:%d=>socks: Listening", rsocks), 5*time.Second)
	conn, err := harness.SocksConnect(fmt.Sprintf("127.0.0.1:%d", rsocks), echo)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	conn.SetDeadline(time.Now().Add(5 * time.Second))
	msg := []byte("reverse through the chain")
	if _, err := conn.Write(msg); err != nil {
		t.Fatal(err)
	}
	got := make([]byte, len(msg))
	if _, err := io.ReadFull(conn, got); err != nil || string(got) != string(msg) {
		t.Fatalf("got %q, %v", got, err)
	}
}

// Each hop authenticated and pinned on its own: hop 1's password from the chain file's
// auth_env, its fingerprint from the file; the last hop's from the client's own flags.
func TestExtChainFilePerHopAuthAndFingerprint(t *testing.T) {
	harness.RequireClient(t, "rust")
	echo := harness.StartEcho(t)
	local := fmt.Sprintf("127.0.0.1:%d", harness.FreePort(t))
	b := harness.StartServer(t, "--authfile", harness.WriteAuthFile(t, "bob", "pass-b", only(echo)))
	a := harness.StartServer(t, "--authfile", harness.WriteAuthFile(t, "alice", "pass-a", only(b.Addr())))
	chain := chainFile(t, map[string]any{
		"server":      a.Addr(),
		"auth_env":    "CHAIN_HOP1_AUTH",
		"fingerprint": a.Fingerprint(t),
	})
	last := chainVia(b, chain, "--auth", "bob:pass-b", "--fingerprint", b.Fingerprint(t))
	startChain(t, last, []string{"CHAIN_HOP1_AUTH=alice:pass-a"}, local+":"+echo)
	harness.AssertRoundTrip(t, local)
	a.WaitLog(t, "Open (user=alice", 5*time.Second)
	b.WaitLog(t, "Open (user=bob", 5*time.Second)
}

// Hop 1 pinned to the wrong key: the error names hop#1, and nothing reaches hop 2.
func TestExtChainWrongFingerprintNamesTheHop(t *testing.T) {
	harness.RequireClient(t, "rust")
	a := harness.StartServer(t)
	b := harness.StartServer(t)
	chain := chainFile(t, map[string]any{"server": a.Addr(), "fingerprint": b.Fingerprint(t)})
	c := harness.SpawnClient(t, chainVia(b, chain), fmt.Sprintf("127.0.0.1:%d:127.0.0.1:1", harness.FreePort(t)))
	waitLine(t, c, 10*time.Second, "hop#1("+a.Addr()+")", "Invalid fingerprint")
	if strings.Contains(b.Logs(), "Open (") {
		t.Fatalf("hop 2 was reached:\n%s", b.Logs())
	}
}

// Hop 1's server does not let the user reach hop 2: Go's ACL refuses the stdio declaration at
// once, and the client reports it under hop#1.
func TestExtChainDeniedNextHopNamesTheHop(t *testing.T) {
	harness.RequireClient(t, "rust")
	a := harness.StartServer(t, "--authfile", harness.WriteAuthFile(t, "alice", "pass-a", only("127.0.0.1:1")))
	b := harness.StartServer(t)
	chain := chainFile(t, map[string]any{"server": a.Addr(), "auth": "alice:pass-a"})
	c := harness.SpawnClient(t, chainVia(b, chain), fmt.Sprintf("127.0.0.1:%d:127.0.0.1:1", harness.FreePort(t)))
	waitLine(t, c, 10*time.Second, "hop#1("+a.Addr()+")", "access to '"+b.Addr()+"' denied")
	if strings.Contains(b.Logs(), "Open (") {
		t.Fatalf("hop 2 was reached:\n%s", b.Logs())
	}
}

// The middle hop's server restarts: the last hop's session drops and comes back as soon as
// the middle hop is up again, without waiting out a backoff of its own (0012 §5), and hop 1's
// session stays up throughout.
func TestExtChainMiddleHopRestart(t *testing.T) {
	harness.RequireClient(t, "rust")
	a := harness.StartServer(t)
	b := harness.StartServer(t)
	c := harness.StartServer(t)
	remote, local := echoRemote(t)
	startChain(t, chainVia(c, hops(a, b)), nil, remote)
	harness.AssertRoundTrip(t, local)
	b.Restart(t)
	back := time.Now()
	c.WaitLogCount(t, "Open (", 2, 15*time.Second)
	if took := time.Since(back); took > 5*time.Second {
		t.Errorf("the last hop took %s to come back after the middle hop", took)
	}
	harness.AssertRoundTrip(t, local)
	if n := strings.Count(a.Logs(), "Open ("); n != 1 || strings.Contains(a.Logs(), "Close (") {
		t.Fatalf("hop 1's session did not stay up (%d opens):\n%s", n, a.Logs())
	}
}

// --chain is an extension flag (maintainer's decision): without --extended it is a usage
// error that names --extended.
func TestExtChainNeedsExtended(t *testing.T) {
	harness.RequireClient(t, "rust")
	r := harness.Run(t, harness.Cmd{
		Bin:  harness.ClientBin(t),
		Args: []string{"client", "--chain", "127.0.0.1:1", "127.0.0.1:2", "3000"},
	}, 20*time.Second)
	if r.Code != 1 || !strings.Contains(r.Stderr, "flag --chain requires --extended") {
		t.Fatalf("exit %d, stderr:\n%s", r.Code, r.Stderr)
	}
}
