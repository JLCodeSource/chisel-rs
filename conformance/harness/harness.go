// Package harness is a black-box test harness for chisel binaries. It only
// uses executables and the network; it never imports chisel packages.
package harness

import (
	"bytes"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"
)

// FreePort returns a TCP port on 127.0.0.1 that was free a moment ago.
func FreePort(t testing.TB) int {
	t.Helper()
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("free port: %v", err)
	}
	defer l.Close()
	return l.Addr().(*net.TCPAddr).Port
}

// TryWaitPort polls addr until it accepts a TCP connection or timeout.
func TryWaitPort(addr string, timeout time.Duration) error {
	deadline := time.Now().Add(timeout)
	for {
		c, err := net.DialTimeout("tcp", addr, 200*time.Millisecond)
		if err == nil {
			c.Close()
			return nil
		}
		if time.Now().After(deadline) {
			return fmt.Errorf("timed out after %s waiting for %s: %w", timeout, addr, err)
		}
		time.Sleep(25 * time.Millisecond)
	}
}

// WaitPort fails the test if addr does not accept connections within timeout.
func WaitPort(t testing.TB, addr string, timeout time.Duration) {
	t.Helper()
	if err := TryWaitPort(addr, timeout); err != nil {
		t.Fatal(err)
	}
}

// Cmd describes a process to spawn.
type Cmd struct {
	Bin  string
	Args []string
	Env  []string // extra KEY=VALUE entries appended to the current environment
}

// Proc is a running child process with captured output.
type Proc struct {
	cmd  *exec.Cmd
	buf  *syncBuf
	done chan struct{}
	name string
}

type syncBuf struct {
	mu sync.Mutex
	b  bytes.Buffer
}

func (s *syncBuf) Write(p []byte) (int, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.b.Write(p)
}

func (s *syncBuf) String() string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.b.String()
}

// Spawn starts the process. It is always stopped at test cleanup, and its
// combined output is logged if the test failed.
func Spawn(t testing.TB, c Cmd) *Proc {
	t.Helper()
	cmd := exec.Command(c.Bin, c.Args...)
	cmd.Env = append(os.Environ(), c.Env...)
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	buf := &syncBuf{}
	cmd.Stdout, cmd.Stderr = buf, buf
	if err := cmd.Start(); err != nil {
		t.Fatalf("spawn %s: %v", c.Bin, err)
	}
	p := &Proc{cmd: cmd, buf: buf, done: make(chan struct{}), name: filepath.Base(c.Bin)}
	go func() { cmd.Wait(); close(p.done) }()
	t.Cleanup(func() {
		p.Stop()
		if t.Failed() {
			t.Logf("---- %s %s output ----\n%s", p.name, strings.Join(c.Args, " "), p.Logs())
		}
	})
	return p
}

// Logs returns the combined stdout/stderr captured so far.
func (p *Proc) Logs() string { return p.buf.String() }

// Exited reports whether the process has terminated.
func (p *Proc) Exited() bool {
	select {
	case <-p.done:
		return true
	default:
		return false
	}
}

// Stop terminates the process group (SIGTERM, then SIGKILL) and waits.
func (p *Proc) Stop() {
	if p.Exited() {
		return
	}
	pgid := p.cmd.Process.Pid
	syscall.Kill(-pgid, syscall.SIGTERM)
	select {
	case <-p.done:
		return
	case <-time.After(2 * time.Second):
	}
	syscall.Kill(-pgid, syscall.SIGKILL)
	<-p.done
}

// WaitLog fails the test unless substr appears in the output within timeout.
func (p *Proc) WaitLog(t testing.TB, substr string, timeout time.Duration) {
	t.Helper()
	deadline := time.Now().Add(timeout)
	for !strings.Contains(p.Logs(), substr) {
		if p.Exited() && !strings.Contains(p.Logs(), substr) {
			t.Fatalf("%s exited before logging %q", p.name, substr)
		}
		if time.Now().After(deadline) {
			t.Fatalf("timed out after %s waiting for log %q", timeout, substr)
		}
		time.Sleep(25 * time.Millisecond)
	}
}

// StartEcho starts a TCP echo server and returns its address.
func StartEcho(t testing.TB) string {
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
			go func() { defer c.Close(); io.Copy(c, c) }()
		}
	}()
	return l.Addr().String()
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

var validTags = map[string]bool{"mvp": true, "viable": true, "parity": true}

var tagRe = regexp.MustCompile(`(?m)^//\s*conformance:tags\s+(.*)$\n(?://.*\n)*func (Test\w+)\(`)

// ParseTags extracts `// conformance:tags a b` comments directly preceding
// Test functions. Unknown tags are an error.
func ParseTags(src []byte) (map[string][]string, error) {
	out := map[string][]string{}
	for _, m := range tagRe.FindAllSubmatch(src, -1) {
		tags := strings.Fields(string(m[1]))
		for _, tag := range tags {
			if !validTags[tag] {
				return nil, fmt.Errorf("unknown tag %q on %s", tag, m[2])
			}
		}
		out[string(m[2])] = tags
	}
	return out, nil
}

var buildOnce sync.Once
var builtBin string
var buildErr error

// ServerBin resolves CHISEL_SERVER_BIN or builds the Go chisel from the repo root.
func ServerBin(t testing.TB) string { t.Helper(); return resolve(t, "CHISEL_SERVER_BIN") }

// ClientBin resolves CHISEL_CLIENT_BIN or builds the Go chisel from the repo root.
func ClientBin(t testing.TB) string { t.Helper(); return resolve(t, "CHISEL_CLIENT_BIN") }

func resolve(t testing.TB, env string) string {
	t.Helper()
	if p := os.Getenv(env); p != "" {
		return p
	}
	buildOnce.Do(func() { builtBin, buildErr = buildGo() })
	if buildErr != nil {
		t.Fatalf("%s unset and building Go chisel failed: %v", env, buildErr)
	}
	return builtBin
}

func repoRoot() (string, error) {
	dir, err := os.Getwd()
	if err != nil {
		return "", err
	}
	for {
		if b, err := os.ReadFile(filepath.Join(dir, "go.mod")); err == nil &&
			bytes.HasPrefix(b, []byte("module github.com/jpillora/chisel\n")) {
			return dir, nil
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return "", errors.New("chisel repo root not found")
		}
		dir = parent
	}
}

func buildGo() (string, error) {
	root, err := repoRoot()
	if err != nil {
		return "", err
	}
	dir, err := os.MkdirTemp("", "chisel-conformance-")
	if err != nil {
		return "", err
	}
	out := filepath.Join(dir, "chisel")
	cmd := exec.Command("go", "build", "-o", out, ".")
	cmd.Dir = root
	if b, err := cmd.CombinedOutput(); err != nil {
		return "", fmt.Errorf("%v\n%s", err, b)
	}
	return out, nil
}
