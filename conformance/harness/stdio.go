package harness

import (
	"bytes"
	"io"
	"os/exec"
	"syscall"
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
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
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
		syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL)
		<-done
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
