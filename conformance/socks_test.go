package conformance_test

import (
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// Ported from test/e2e/socks_test.go (TestSocksEndToEnd, plus its
// "reverse socks" TODO) and test/e2e/acl_socks_test.go. TCP only; UDP SOCKS
// is covered by its own bead.
//
// Original cases accounted for:
//   TestSocksEndToEnd         -> TestSocksEndToEnd (socks-only ACL user)
//   TestSocksChannelDenied    -> TestSocksChannelDenied
//   TestSocksChannelAllowed   -> TestSocksChannelAllowed
//   TestSocksRemoteConfigACL  -> TestSocksRemoteConfigACL
// Added: forward without auth, reverse socks, SOCKS5 disabled by default,
// and unreachable-target failure.

// socksUsers writes an authfile granting user:pass the given address regexes.
func socksUsers(t *testing.T, addrs ...string) string {
	t.Helper()
	quoted := make([]string, len(addrs))
	for i, a := range addrs {
		quoted[i] = fmt.Sprintf("%q", a)
	}
	f := filepath.Join(t.TempDir(), "users.json")
	body := fmt.Sprintf(`{"user:pass": [%s]}`, strings.Join(quoted, ","))
	if err := os.WriteFile(f, []byte(body), 0o600); err != nil {
		t.Fatal(err)
	}
	return f
}

// assertSocksPost POSTs "foo" to the append server through the SOCKS5 proxy
// at proxyAddr, retrying until the tunnel is up.
func assertSocksPost(t *testing.T, proxyAddr string, file harness.AppendServer) {
	t.Helper()
	var body string
	deadline := time.Now().Add(5 * time.Second)
	for {
		resp, err := (&http.Client{
			Timeout:   2 * time.Second,
			Transport: &http.Transport{DialContext: harness.SocksDialContext(proxyAddr)},
		}).Post("http://"+file.Addr+"/", "text/plain", strings.NewReader("foo"))
		if err == nil {
			b, _ := io.ReadAll(resp.Body)
			resp.Body.Close()
			body = string(b)
			break
		}
		if time.Now().After(deadline) {
			t.Fatalf("no response through socks: %v", err)
		}
		time.Sleep(100 * time.Millisecond)
	}
	if body != "foo!" {
		t.Fatalf("expected \"foo!\" through socks, got %q", body)
	}
}

// http client -> client SOCKS5 -> tunnel -> server SOCKS5 -> endpoint, for a
// user granted only "^socks$" (both the config-time and per-channel ACL
// checks must agree on the "socks" token).
// conformance:tags viable
func TestSocksEndToEnd(t *testing.T) {
	file := harness.StartAppendServer(t)
	srv := harness.StartServer(t, "--key", "socks-e2e", "--socks5", "--authfile", socksUsers(t, `^socks$`))
	local := harness.FreePort(t)
	harness.StartClient(t, srv.Via("--auth", "user:pass"), fmt.Sprintf("127.0.0.1:%d:socks", local))
	assertSocksPost(t, fmt.Sprintf("127.0.0.1:%d", local), file)
}

// conformance:tags viable
func TestSocksForwardNoAuth(t *testing.T) {
	file := harness.StartAppendServer(t)
	srv := harness.StartServer(t, "--socks5")
	local := harness.FreePort(t)
	harness.StartClient(t, srv, fmt.Sprintf("127.0.0.1:%d:socks", local))
	assertSocksPost(t, fmt.Sprintf("127.0.0.1:%d", local), file)
}

// A connect to a closed port is reported as a SOCKS failure, not a hang.
// conformance:tags viable
func TestSocksConnectRefusedReportsFailure(t *testing.T) {
	srv := harness.StartServer(t, "--socks5")
	local := harness.FreePort(t)
	harness.StartClient(t, srv, fmt.Sprintf("127.0.0.1:%d:socks", local))
	addr := fmt.Sprintf("127.0.0.1:%d", local)
	harness.WaitPort(t, addr, portWait)
	closed := harness.FreePort(t)
	conn, err := harness.SocksConnect(addr, fmt.Sprintf("127.0.0.1:%d", closed))
	if err == nil {
		conn.Close()
		t.Fatal("expected socks connect to a closed port to fail")
	}
	if !strings.Contains(err.Error(), "reply") {
		t.Fatalf("expected a SOCKS reply failure, got %v", err)
	}
}

// SOCKS-client -> [server -> client SOCKS] -> endpoint (the original's TODO).
// conformance:tags viable
func TestSocksReverse(t *testing.T) {
	file := harness.StartAppendServer(t)
	srv := harness.StartServer(t, "--reverse")
	remote := harness.FreePort(t)
	harness.StartClient(t, srv, fmt.Sprintf("R:127.0.0.1:%d:socks", remote))
	assertSocksPost(t, fmt.Sprintf("127.0.0.1:%d", remote), file)
}

// SOCKS5 is opt-in: without --socks5 the server refuses the socks channel,
// so a connect through the client's SOCKS listener fails.
// conformance:tags viable
func TestSocksDisabledWithoutFlag(t *testing.T) {
	file := harness.StartAppendServer(t)
	srv := harness.StartServer(t)
	local := harness.FreePort(t)
	harness.StartClient(t, srv, fmt.Sprintf("127.0.0.1:%d:socks", local))
	addr := fmt.Sprintf("127.0.0.1:%d", local)
	harness.WaitPort(t, addr, portWait)
	if conn, err := harness.SocksConnect(addr, file.Addr); err == nil {
		// a connection may be accepted before the channel is refused; it
		// must not carry traffic.
		defer conn.Close()
		conn.SetDeadline(time.Now().Add(3 * time.Second))
		fmt.Fprintf(conn, "POST / HTTP/1.0\r\nContent-Length: 3\r\n\r\nfoo")
		if b, _ := io.ReadAll(conn); strings.Contains(string(b), "foo!") {
			t.Fatalf("socks worked although the server has no --socks5: %q", b)
		}
	}
}

// A modified client cannot open a "socks" channel directly when the user's
// ACL has no entry matching "socks".
// conformance:tags viable
func TestSocksChannelDenied(t *testing.T) {
	srv := harness.StartServer(t, "--socks5", "--authfile", socksUsers(t, `^127\.0\.0\.1:80$`))
	sc := harness.DialSSH(t, srv.Port, "user", "pass")
	defer sc.Close()
	sc.SendConfig(t)
	ch, _, err := sc.OpenChannel("chisel", []byte("socks"))
	if err == nil {
		ch.Close()
		t.Fatal("socks channel accepted despite ACL without a socks entry")
	}
}

// A user with a "^socks$" entry gets a working SOCKS5 handshake on a raw
// channel.
// conformance:tags viable
func TestSocksChannelAllowed(t *testing.T) {
	srv := harness.StartServer(t, "--socks5", "--authfile", socksUsers(t, `^socks$`))
	sc := harness.DialSSH(t, srv.Port, "user", "pass")
	defer sc.Close()
	sc.SendConfig(t)
	ch, reqs, err := sc.OpenChannel("chisel", []byte("socks"))
	if err != nil {
		t.Fatalf("socks channel rejected for authorized user: %v", err)
	}
	go func() {
		for r := range reqs {
			if r.WantReply {
				r.Reply(false, nil)
			}
		}
	}()
	defer ch.Close()
	if _, err := ch.Write([]byte{0x05, 0x01, 0x00}); err != nil {
		t.Fatal(err)
	}
	reply := make([]byte, 2)
	if _, err := io.ReadFull(ch, reply); err != nil {
		t.Fatal(err)
	}
	if reply[0] != 0x05 || reply[1] != 0x00 {
		t.Fatalf("unexpected SOCKS5 reply: %v", reply)
	}
}

// Declared socks remotes are checked against the "socks" token at config
// time.
// conformance:tags viable
func TestSocksRemoteConfigACL(t *testing.T) {
	denied := harness.StartServer(t, "--socks5", "--authfile", socksUsers(t, `^127\.0\.0\.1:80$`))
	sc := harness.DialSSH(t, denied.Port, "user", "pass")
	defer sc.Close()
	if ok, reply := sc.TrySendConfig(t, "5000:socks"); ok {
		t.Fatalf("socks remote accepted at config time without a socks ACL entry: %s", reply)
	}

	allowed := harness.StartServer(t, "--socks5", "--authfile", socksUsers(t, `^socks$`))
	sc2 := harness.DialSSH(t, allowed.Port, "user", "pass")
	defer sc2.Close()
	sc2.SendConfig(t, "5000:socks")
}
