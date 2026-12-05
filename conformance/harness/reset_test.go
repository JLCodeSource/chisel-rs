package harness

import (
	"errors"
	"fmt"
	"net"
	"os"
	"syscall"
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

// assertDialCut checks a connection dialled to a proxy that is down, given what
// the dial returned: the proxy must still be listening and must cut it. The cut
// can reach the dialler before its connect has completed, failing the dial with
// a reset (crs-5g1q); a port nothing listens on refuses instead.
func assertDialCut(t *testing.T, what string, c net.Conn, err error) {
	t.Helper()
	if err != nil && errors.Is(err, resetErrno(t)) {
		return
	}
	if err != nil {
		t.Fatalf("%s: the proxy stopped listening when down: %v", what, err)
	}
	defer c.Close()
	assertCut(t, what, c)
}

// resetErrno is the errno this platform fails a read with when the peer has
// reset the connection (ECONNRESET on unix, WSAECONNRESET on Windows), found by
// making one reset happen rather than hard-coding it per platform.
func resetErrno(t *testing.T) syscall.Errno {
	t.Helper()
	addr := StartTCP(t, func(c net.Conn) {
		c.Read(make([]byte, 1))
		Reset(c)
	})
	c, err := net.Dial("tcp", addr)
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	c.Write([]byte("x"))
	_, err = c.Read(make([]byte, 1))
	var errno syscall.Errno
	if !errors.As(err, &errno) {
		t.Fatalf("read after a reset: got %v, want a syscall.Errno", err)
	}
	return errno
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
	assertDialCut(t, "connection made while down", fresh, err)

	p.Up()
	AssertRoundTrip(t, addr)
}
