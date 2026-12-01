package conformance_test

import (
	"fmt"
	"io"
	"net"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// Ports of test/e2e/halfclose_test.go.

// startReadAllReplier listens and, per connection, reads until EOF, then
// replies with the data plus "!" and closes.
func startReadAllReplier(t *testing.T) string {
	t.Helper()
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { l.Close() })
	go func() {
		for {
			c, err := l.Accept()
			if err != nil {
				return
			}
			go func(c net.Conn) {
				defer c.Close()
				b, _ := io.ReadAll(c)
				c.Write(append(b, '!'))
			}(c)
		}
	}()
	return l.Addr().String()
}

// The client sends, half-closes its write side, and the target only replies
// after reading EOF: the reply must still arrive. Original:
// TestHalfCloseThroughTunnel.
//
// conformance:tags viable
func TestHalfCloseThroughTunnel(t *testing.T) {
	target := startReadAllReplier(t)
	srv := harness.StartServer(t)
	local := harness.FreePort(t)
	harness.StartClient(t, srv, fmt.Sprintf("127.0.0.1:%d:%s", local, target))
	assertHalfCloseReply(t, fmt.Sprintf("127.0.0.1:%d", local))
}

// Same through a reverse tunnel (listener on the server, target on the client side).
//
// conformance:tags viable
func TestHalfCloseThroughReverseTunnel(t *testing.T) {
	target := startReadAllReplier(t)
	srv := harness.StartServer(t, "--reverse")
	local := harness.FreePort(t)
	harness.StartClient(t, srv, fmt.Sprintf("R:127.0.0.1:%d:%s", local, target))
	addr := fmt.Sprintf("127.0.0.1:%d", local)
	harness.WaitPort(t, addr, 5*time.Second)
	assertHalfCloseReply(t, addr)
}

func assertHalfCloseReply(t *testing.T, addr string) {
	t.Helper()
	harness.WaitPort(t, addr, 5*time.Second)
	conn, err := net.Dial("tcp", addr)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	conn.SetDeadline(time.Now().Add(5 * time.Second))
	if _, err := conn.Write([]byte("hello")); err != nil {
		t.Fatal(err)
	}
	if err := conn.(*net.TCPConn).CloseWrite(); err != nil {
		t.Fatal(err)
	}
	b, err := io.ReadAll(conn)
	if err != nil {
		t.Fatalf("read reply: %v", err)
	}
	if got := string(b); got != "hello!" {
		t.Fatalf("got %q, want %q", got, "hello!")
	}
}

// When the exit side cannot reach the target the SSH channel is rejected, so
// the failure propagates. Original: TestDialFailureRejectsChannel.
//
// conformance:tags viable
func TestDialFailureRejectsChannel(t *testing.T) {
	dead := harness.FreePort(t)
	srv := harness.StartServer(t)
	sc := harness.DialSSH(t, srv.Port, "", "")
	sc.SendConfig(t, fmt.Sprintf("0.0.0.0:%d:127.0.0.1:%d", dead, dead))
	ch, _, err := sc.OpenChannel("chisel", []byte(fmt.Sprintf("127.0.0.1:%d", dead)))
	if err == nil {
		ch.Close()
		t.Fatal("channel to unreachable target was accepted")
	}
}

// A local connection to a tunnel whose target is dead is closed promptly
// with no data. Original: TestDialFailureClosesLocalConn.
//
// conformance:tags viable
func TestDialFailureClosesLocalConn(t *testing.T) {
	dead := harness.FreePort(t)
	srv := harness.StartServer(t)
	local := harness.FreePort(t)
	harness.StartClient(t, srv, fmt.Sprintf("127.0.0.1:%d:127.0.0.1:%d", local, dead))
	addr := fmt.Sprintf("127.0.0.1:%d", local)
	harness.WaitPort(t, addr, 5*time.Second)
	conn, err := net.Dial("tcp", addr)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	conn.SetReadDeadline(time.Now().Add(5 * time.Second))
	n, err := conn.Read(make([]byte, 8))
	if err != io.EOF {
		t.Fatalf("expected prompt EOF, got n=%d err=%v", n, err)
	}
}

// A SOCKS CONNECT stream half-closes like a plain tunnel (go-socks5 proxies
// each direction and CloseWrites the other side): the target replies only
// after EOF and the reply must still arrive.
//
// conformance:tags viable
func TestHalfCloseThroughSocks(t *testing.T) {
	target := startReadAllReplier(t)
	srv := harness.StartServer(t, "--socks5")
	local := harness.FreePort(t)
	harness.StartClient(t, srv, fmt.Sprintf("127.0.0.1:%d:socks", local))
	addr := fmt.Sprintf("127.0.0.1:%d", local)
	harness.WaitPort(t, addr, 5*time.Second)
	conn, err := harness.SocksConnect(addr, target)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	conn.SetDeadline(time.Now().Add(5 * time.Second))
	if _, err := conn.Write([]byte("hello")); err != nil {
		t.Fatal(err)
	}
	if err := conn.(*net.TCPConn).CloseWrite(); err != nil {
		t.Fatal(err)
	}
	b, err := io.ReadAll(conn)
	if err != nil {
		t.Fatalf("read reply: %v", err)
	}
	if got := string(b); got != "hello!" {
		t.Fatalf("got %q, want %q", got, "hello!")
	}
}
