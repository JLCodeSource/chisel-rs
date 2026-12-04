package harness

import (
	"bytes"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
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
	Dir  string   // working directory; empty means the test's own
}

// Proc is a running child process with captured output.
type Proc struct {
	cmd  *exec.Cmd
	buf  *syncBuf
	done chan struct{}
	name string
}

type syncBuf struct {
	mu     sync.Mutex
	b      bytes.Buffer
	chunks []chunk // arrival time of every write, in order
}

// chunk marks that the buffer reached length end at time at.
type chunk struct {
	end int
	at  time.Time
}

func (s *syncBuf) Write(p []byte) (int, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	n, err := s.b.Write(p)
	s.chunks = append(s.chunks, chunk{end: s.b.Len(), at: time.Now()})
	return n, err
}

// timesOf returns, for each occurrence of substr, when the write that
// contained its first byte arrived.
func (s *syncBuf) timesOf(substr string) []time.Time {
	s.mu.Lock()
	defer s.mu.Unlock()
	var ts []time.Time
	out, i := s.b.String(), 0
	for from := 0; ; from = i + len(substr) {
		j := strings.Index(out[from:], substr)
		if j < 0 {
			return ts
		}
		i = from + j
		k := sort.Search(len(s.chunks), func(k int) bool { return s.chunks[k].end > i })
		ts = append(ts, s.chunks[k].at)
	}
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
	cmd.Dir = c.Dir
	cmd.SysProcAttr = groupAttr()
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

// Pid returns the operating-system process id.
func (p *Proc) Pid() int { return p.cmd.Process.Pid }

// Logs returns the combined stdout/stderr captured so far.
func (p *Proc) Logs() string { return p.buf.String() }

// LogTimes returns when each occurrence of substr reached the harness, in
// output order. Pipe writes are line-sized in practice, so this is the time the
// process logged the line, to within scheduling jitter.
func (p *Proc) LogTimes(substr string) []time.Time { return p.buf.timesOf(substr) }

// Exited reports whether the process has terminated.
func (p *Proc) Exited() bool {
	select {
	case <-p.done:
		return true
	default:
		return false
	}
}

// Signal sends sig to the process itself (not its group), like `kill -SIG pid`. On Windows it
// skips the test instead, with the reason (procgroup_windows.go).
func (p *Proc) Signal(t testing.TB, sig syscall.Signal) {
	t.Helper()
	signal(t, p.cmd.Process, p.name, sig)
}

// Stop terminates the process group (SIGTERM, then SIGKILL after 2s) and waits. On Windows
// it kills the process at once.
func (p *Proc) Stop() {
	if p.Exited() {
		return
	}
	stopGroup(p.cmd.Process, p.done, nil)
}

// stopGrace is how long a stopping process gets between SIGTERM and SIGKILL.
const stopGrace = 2 * time.Second

// stopGroup terminates p's process group (SIGTERM), runs unblock (if not nil) for a process
// that needs more than the signal to get out of a blocking read, and SIGKILLs the group if
// it has not exited within stopGrace. It returns once done is closed. A clean exit matters
// beyond tidiness: a SIGKILLed instrumented binary writes no coverage counters (crs-i0t).
func stopGroup(p *os.Process, done <-chan struct{}, unblock func()) {
	terminateGroup(p)
	if unblock != nil {
		unblock()
	}
	select {
	case <-done:
	case <-time.After(stopGrace):
		killGroup(p)
		<-done
	}
}

// WaitLog fails the test unless substr appears in the output within timeout.
func (p *Proc) WaitLog(t testing.TB, substr string, timeout time.Duration) {
	t.Helper()
	p.WaitLogCount(t, substr, 1, timeout)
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
	if err := p.awaitLogCount(substr, n, timeout); err != nil {
		t.Fatal(err)
	}
}

// awaitLogCount waits until substr appears at least n times in the output, and
// fails if the process exits first or timeout passes.
func (p *Proc) awaitLogCount(substr string, n int, timeout time.Duration) error {
	deadline := time.Now().Add(timeout)
	for strings.Count(p.Logs(), substr) < n {
		if p.Exited() && strings.Count(p.Logs(), substr) < n {
			return fmt.Errorf("%s exited before logging %q (x%d)", p.name, substr, n)
		}
		if time.Now().After(deadline) {
			return fmt.Errorf("timed out after %s waiting for log %q x%d", timeout, substr, n)
		}
		time.Sleep(25 * time.Millisecond)
	}
	return nil
}
