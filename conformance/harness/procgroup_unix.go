//go:build !windows

package harness

import (
	"os"
	"syscall"
	"testing"
)

// groupAttr starts the process in its own process group, so Stop reaches any child it spawns.
func groupAttr() *syscall.SysProcAttr { return &syscall.SysProcAttr{Setpgid: true} }

// terminateGroup asks the process group to stop (SIGTERM).
func terminateGroup(p *os.Process) { syscall.Kill(-p.Pid, syscall.SIGTERM) }

// killGroup kills the process group (SIGKILL).
func killGroup(p *os.Process) { syscall.Kill(-p.Pid, syscall.SIGKILL) }

// signal sends sig to the process itself (not its group), like `kill -SIG pid`.
func signal(t testing.TB, p *os.Process, name string, sig syscall.Signal) {
	t.Helper()
	if err := p.Signal(sig); err != nil {
		t.Fatalf("signal %s to %s: %v", sig, name, err)
	}
}
