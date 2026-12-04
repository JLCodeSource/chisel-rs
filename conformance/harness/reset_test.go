package harness

import (
	"errors"
	"fmt"
	"net"
	"os"
	"testing"
	"time"
)

// assertCut writes to c and fails unless the read that follows fails at once:
// the proxy cut the connection instead of forwarding it to the echo target.
func assertCut(t *testing.T, what string, c net.Conn) {
	t.Helper()
	c.Write([]byte("ping"))
	c.SetReadDeadline(time.Now().Add(5 * time.Second))
	_, err := c.Read(make([]byte, 16))
	if err == nil || errors.Is(err, os.ErrDeadlineExceeded) {
		t.Fatalf("%s: read returned %v, want the connection cut", what, err)
	}
}

// Down cuts the connections the proxy holds and every new one until Up, which
// forwards again, all on the same port.
func TestResetProxyDownCutsConnectionsUntilUp(t *testing.T) {
	p := StartResetProxy(t, StartEcho(t))
	addr := fmt.Sprintf("127.0.0.1:%d", p.Port)
	held, err := net.Dial("tcp", addr)
	if err != nil {
		t.Fatal(err)
	}
	defer held.Close()
	AssertRoundTrip(t, addr)

	p.Down()
	assertCut(t, "connection held across Down", held)
	fresh, err := net.Dial("tcp", addr)
	if err != nil {
		t.Fatalf("the proxy stopped listening when down: %v", err)
	}
	defer fresh.Close()
	assertCut(t, "connection made while down", fresh)

	p.Up()
	AssertRoundTrip(t, addr)
}
