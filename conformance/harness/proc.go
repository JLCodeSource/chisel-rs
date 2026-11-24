package harness

import (
	"bytes"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"
)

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

// Signal sends sig to the process itself (not its group), like `kill -SIG pid`.
func (p *Proc) Signal(t testing.TB, sig syscall.Signal) {
	t.Helper()
	if err := p.cmd.Process.Signal(sig); err != nil {
		t.Fatalf("signal %s to %s: %v", sig, p.name, err)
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

// WaitExit waits for the process to terminate and returns its exit code
// (-1 if it was killed by a signal). It fails the test on timeout.
func (p *Proc) WaitExit(t testing.TB, timeout time.Duration) int {
	t.Helper()
	select {
	case <-p.done:
		return p.cmd.ProcessState.ExitCode()
	case <-time.After(timeout):
		t.Fatalf("%s still running after %s", p.name, timeout)
		return 0
	}
}

// WaitLogCount fails the test unless substr appears at least n times in the
// output within timeout.
func (p *Proc) WaitLogCount(t testing.TB, substr string, n int, timeout time.Duration) {
	t.Helper()
	deadline := time.Now().Add(timeout)
	for strings.Count(p.Logs(), substr) < n {
		if p.Exited() && strings.Count(p.Logs(), substr) < n {
			t.Fatalf("%s exited before logging %q %d times", p.name, substr, n)
		}
		if time.Now().After(deadline) {
			t.Fatalf("timed out after %s waiting for log %q x%d", timeout, substr, n)
		}
		time.Sleep(25 * time.Millisecond)
	}
}
