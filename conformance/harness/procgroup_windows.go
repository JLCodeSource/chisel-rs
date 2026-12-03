//go:build windows

package harness

import (
	"os"
	"syscall"
	"testing"
)

// groupAttr starts the process in a new process group, so it gets no console Ctrl-C meant for
// the test binary.
func groupAttr() *syscall.SysProcAttr {
	return &syscall.SysProcAttr{CreationFlags: syscall.CREATE_NEW_PROCESS_GROUP}
}

// terminateGroup: Windows has no SIGTERM for another process, so stopping is killing.
func terminateGroup(p *os.Process) { p.Kill() }

// killGroup kills the process. chisel spawns no children of its own.
func killGroup(p *os.Process) { p.Kill() }

// signal skips the test: POSIX signals cannot be sent to another process on Windows (Go's
// os.Process.Signal supports only os.Kill there), and chisel's Windows shutdown path is a
// console Ctrl-C event that a separate test process cannot deliver. See
// docs/conformance-platforms.md.
func signal(t testing.TB, _ *os.Process, name string, sig syscall.Signal) {
	t.Helper()
	t.Skipf("windows: cannot send POSIX signal %d to %s from another process (docs/conformance-platforms.md)", int(sig), name)
}
