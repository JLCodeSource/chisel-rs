package harness

import (
	"bytes"
	"io"
	"net"
	"net/http"
	"testing"
	"time"
)

// StartTCP listens on a free local port until test cleanup, runs handle in
// its own goroutine for every connection it accepts, and returns the address.
func StartTCP(t testing.TB, handle func(net.Conn)) string {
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
			go handle(c)
		}
	}()
	return l.Addr().String()
}

// StartEcho starts a TCP echo server and returns its address.
func StartEcho(t testing.TB) string {
	t.Helper()
	return StartTCP(t, func(c net.Conn) { defer c.Close(); io.Copy(c, c) })
}

// StartHTTP starts an HTTP server with h and returns its address.
func StartHTTP(t testing.TB, h http.Handler) string {
	t.Helper()
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	srv := &http.Server{Handler: h}
	go srv.Serve(l)
	t.Cleanup(func() { srv.Close() })
	return l.Addr().String()
}

// AssertRoundTrip dials addr, writes a payload and expects it echoed back.
func AssertRoundTrip(t testing.TB, addr string) {
	t.Helper()
	c, err := net.DialTimeout("tcp", addr, 5*time.Second)
	if err != nil {
		t.Fatalf("dial %s: %v", addr, err)
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(5 * time.Second))
	msg := []byte("chisel-conformance-roundtrip")
	if _, err := c.Write(msg); err != nil {
		t.Fatalf("write: %v", err)
	}
	got := make([]byte, len(msg))
	if _, err := io.ReadFull(c, got); err != nil {
		t.Fatalf("read: %v", err)
	}
	if !bytes.Equal(got, msg) {
		t.Fatalf("round trip mismatch: %q != %q", got, msg)
	}
}
