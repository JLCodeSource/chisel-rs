//go:build !windows

package harness

import (
	"os"
	"syscall"
)

// lockExclusive blocks until this process holds an exclusive lock on f (flock); closing f
// releases it.
func lockExclusive(f *os.File) error { return syscall.Flock(int(f.Fd()), syscall.LOCK_EX) }
