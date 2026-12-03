//go:build windows

package harness

import (
	"os"

	"golang.org/x/sys/windows"
)

// lockExclusive blocks until this process holds an exclusive lock on f (LockFileEx over the
// whole file, Windows' equivalent of flock); closing f releases it.
func lockExclusive(f *os.File) error {
	var ol windows.Overlapped
	return windows.LockFileEx(windows.Handle(f.Fd()), windows.LOCKFILE_EXCLUSIVE_LOCK, 0, ^uint32(0), ^uint32(0), &ol)
}
