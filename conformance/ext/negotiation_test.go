package ext_test

import (
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/ext"
	"github.com/jpillora/chisel/conformance/harness"
)

// Decision 0005 §3's client log lines.
const (
	notNegotiated = "Server did not negotiate extensions (Go chisel, or chisel-rs without --extended): compatible mode"
	acceptedNone  = "Server accepted no extensions: compatible mode"
)

// tunnelVia connects a client of s with the remote to an echo server, checks a round trip,
// and returns the client.
func tunnelVia(t *testing.T, s *harness.Server) *harness.Proc {
	t.Helper()
	echo := harness.StartEcho(t)
	local := harness.FreePort(t)
	c := harness.StartClient(t, s, fmt.Sprintf("127.0.0.1:%d:%s", local, echo))
	addr := fmt.Sprintf("127.0.0.1:%d", local)
	harness.WaitPort(t, addr, harness.PortWait)
	harness.AssertRoundTrip(t, addr)
	return c
}

// Both sides extended (§2 row 4). No extension exists yet, so they agree on nothing and
// say so, and tunnels work as in plain chisel.
func TestExtNegotiationAgreesOnWhatBothImplement(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	srv := harness.StartServer(t, harness.Extended("rust", "-v", "--extension-domain", ext.Domain)...)
	c := tunnelVia(t, srv.Via(harness.Extended("rust", "-v")...))
	c.WaitLog(t, acceptedNone, 5*time.Second)
	srv.WaitLog(t, "compatible mode (no extensions agreed)", 5*time.Second)
}

// An extended client against chisel-rs without --extended (§2 row 3): the server ignores the
// offer, like Go, and the client says it was not negotiated.
func TestExtNegotiationWithAPlainChiselRsServer(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	srv := harness.StartServer(t, "-v")
	c := tunnelVia(t, srv.Via(harness.Extended("rust", "-v")...))
	c.WaitLog(t, notNegotiated, 5*time.Second)
	if strings.Contains(srv.Logs(), "xtension") {
		t.Fatalf("a plain server logged about extensions:\n%s", srv.Logs())
	}
}

// A client that pins a domain the server does not use (§4) logs it and turns wire-name
// extensions off, keeping the connection.
func TestExtNegotiationPinnedDomainMismatch(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	srv := harness.StartServer(t, harness.Extended("rust", "--extension-domain", ext.Domain)...)
	c := tunnelVia(t, srv.Via(harness.Extended("rust", "--extension-domain", "example.org")...))
	c.WaitLog(t, "Server's extension domain ("+ext.Domain+") is not --extension-domain (example.org): extensions with wire names are off", 5*time.Second)
}

// The extended server's answer on the wire (§2): only for a config that carries an offer,
// with its domain; a config without one (a Go client's) gets Go's empty success.
func TestExtNegotiationServerAnswersOnlyAnOffer(t *testing.T) {
	harness.RequireCombo(t, "rust", "rust")
	srv := harness.StartServer(t, harness.Extended("rust", "--extension-domain", ext.Domain)...)
	offer := `{"Version":"0","Remotes":null,"ChiselRsExtensions":{"V":1,"Offer":{"vpn":[1]}}}`
	want := `{"ChiselRsExtensions":{"V":1,"Accept":{},"Domain":"` + ext.Domain + `"}}`
	if ok, reply := sendConfig(t, srv, offer); !ok || reply != want {
		t.Fatalf("offer: accepted=%v reply %q, want %q", ok, reply, want)
	}
	if ok, reply := sendConfig(t, srv, `{"Version":"0","Remotes":null}`); !ok || reply != "" {
		t.Fatalf("plain config: accepted=%v reply %q, want an empty success", ok, reply)
	}
}

// sendConfig sends payload as a raw `config` request to s; whether it was accepted, and the
// reply payload.
func sendConfig(t *testing.T, s *harness.Server, payload string) (bool, string) {
	t.Helper()
	sc := harness.DialSSH(t, s.Port, "", "")
	defer sc.Close()
	ok, reply, err := sc.SendRequest("config", true, []byte(payload))
	if err != nil {
		t.Fatalf("config request: %v", err)
	}
	return ok, string(reply)
}

// An extended chisel-rs client against Go chisel (§2 row 2): Go ignores the offer, the client
// sees no answer, says so, and works as plain chisel.
func TestExtFallbackNegotiationExtendedClientGoServer(t *testing.T) {
	harness.RequireCombo(t, "rust", "go")
	srv := harness.StartServer(t, "-v")
	c := tunnelVia(t, srv.Via(harness.Extended("rust", "-v")...))
	c.WaitLog(t, notNegotiated, 5*time.Second)
	if strings.Contains(srv.Logs(), "ChiselRsExtensions") {
		t.Fatalf("the Go server saw the offer as more than an unknown key:\n%s", srv.Logs())
	}
}

// What Go chisel does with an offer, on the wire: it ignores the unknown key and replies
// with its empty success, which the extended client reads as "not negotiated".
func TestExtFallbackNegotiationGoServerIgnoresAnOffer(t *testing.T) {
	harness.RequireCombo(t, "rust", "go")
	srv := harness.StartServer(t)
	offer := `{"Version":"0","Remotes":null,"ChiselRsExtensions":{"V":1,"Offer":{"vpn":[1]}}}`
	if ok, reply := sendConfig(t, srv, offer); !ok || reply != "" {
		t.Fatalf("accepted=%v reply %q, want Go's empty success", ok, reply)
	}
}

// A Go client against an extended chisel-rs server (§2 row 5): the server sends no payload,
// which a Go client would read as an error, so the tunnel working is the proof; the server
// logs compatible mode at debug.
func TestExtFallbackNegotiationGoClientExtendedServer(t *testing.T) {
	harness.RequireCombo(t, "go", "rust")
	srv := harness.StartServer(t, harness.Extended("rust", "-v", "--extension-domain", ext.Domain)...)
	tunnelVia(t, srv)
	srv.WaitLog(t, "compatible mode (client did not offer extensions)", 5*time.Second)
}
