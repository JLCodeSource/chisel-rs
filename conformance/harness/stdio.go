package harness

import (
	"bytes"
	"io"
	"net"
	"os/exec"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

// StdioClient is a chisel client whose single remote is `stdio:host:port`,
// with its stdin/stdout exposed.
type StdioClient struct {
	In     io.WriteCloser
	Out    io.Reader
	stderr *syncBuf
}

// StartStdioClient spawns `chisel client <server> <remote>` with pipes.
func StartStdioClient(t testing.TB, s *Server, remote string) *StdioClient {
	t.Helper()
	cmd := exec.Command(ClientBin(t), s.clientArgs([]string{remote})...)
	cmd.SysProcAttr = groupAttr()
	c := &StdioClient{stderr: &syncBuf{}}
	cmd.Stderr = c.stderr
	var err error
	if c.In, err = cmd.StdinPipe(); err != nil {
		t.Fatal(err)
	}
	if c.Out, err = cmd.StdoutPipe(); err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	done := make(chan struct{})
	go func() { cmd.Wait(); close(done) }()
	t.Cleanup(func() {
		// SIGTERM cancels the client; closing stdin then ends the pipe Go's runStdio is
		// blocked in, so it sees the cancel and returns.
		stopGroup(cmd.Process, done, func() { c.In.Close() })
		if t.Failed() {
			t.Logf("---- stdio client stderr ----\n%s", c.stderr.String())
		}
	})
	return c
}

// AssertEcho writes msg to the client's stdin and expects it back on stdout.
func (c *StdioClient) AssertEcho(t testing.TB, msg string) {
	t.Helper()
	got := make(chan []byte, 1)
	go func() {
		b := make([]byte, len(msg))
		io.ReadFull(c.Out, b)
		got <- b
	}()
	if _, err := c.In.Write([]byte(msg)); err != nil {
		t.Fatalf("write stdin: %v", err)
	}
	select {
	case b := <-got:
		if !bytes.Equal(b, []byte(msg)) {
			t.Fatalf("stdio echo mismatch: %q != %q", b, msg)
		}
	case <-time.After(10 * time.Second):
		t.Fatal("timed out waiting for stdio echo")
	}
}

// OneShotEcho is a TCP target that echoes the first read of each connection
// and then closes it, counting accepted connections.
type OneShotEcho struct {
	Addr  string
	count atomic.Int32
}

// Conns reports how many connections the target has accepted so far.
func (o *OneShotEcho) Conns() int { return int(o.count.Load()) }

// StartOneShotEcho starts a OneShotEcho.
func StartOneShotEcho(t testing.TB) *OneShotEcho {
	t.Helper()
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { l.Close() })
	o := &OneShotEcho{Addr: l.Addr().String()}
	go func() {
		for {
			c, err := l.Accept()
			if err != nil {
				return
			}
			o.count.Add(1)
			go func() {
				defer c.Close()
				buf := make([]byte, 4096)
				if n, err := c.Read(buf); err == nil {
					c.Write(buf[:n])
				}
			}()
		}
	}()
	return o
}

// Poke writes one byte to the client's stdin.
func (c *StdioClient) Poke(t testing.TB) {
	t.Helper()
	if _, err := c.In.Write([]byte("x")); err != nil {
		t.Fatalf("write stdin: %v", err)
	}
}

// WaitLog fails the test unless substr appears in the client's stderr within
// timeout.
func (c *StdioClient) WaitLog(t testing.TB, substr string, timeout time.Duration) {
	t.Helper()
	deadline := time.Now().Add(timeout)
	for !strings.Contains(c.Logs(), substr) {
		if time.Now().After(deadline) {
			t.Fatalf("timed out after %s waiting for stdio client log %q", timeout, substr)
		}
		time.Sleep(25 * time.Millisecond)
	}
}

// Logs returns the client's stderr so far.
func (c *StdioClient) Logs() string { return c.stderr.String() }
