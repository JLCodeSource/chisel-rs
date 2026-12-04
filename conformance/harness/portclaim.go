package harness

import (
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"testing"
)

// Cross-process port claims (crs-6pq). Each suite on a machine (the four combos of one
// `make ratchet`, and any other worktree's run at the same time) records the ports it
// hands out as files named after the port, holding the owner's pid. A port claimed by
// another live process is skipped; a claim whose owner has exited is taken over. A claim is
// released when the test that was handed the port ends; one left by a process that died
// first is reclaimed by the next run once that pid is gone.

// claimDir is where claims live: $CHISEL_PORT_CLAIMS, else a per-user directory shared by
// every process of this user whatever its $TMPDIR. "" when none can be created.
func claimDir() string {
	dir := os.Getenv("CHISEL_PORT_CLAIMS")
	if dir == "" {
		base, err := os.UserCacheDir()
		if err != nil {
			base = os.TempDir()
		}
		dir = filepath.Join(base, "chisel-conformance-ports")
	}
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return ""
	}
	return dir
}

// claimPort records port p for this process and returns the claim's path, for releaseClaim.
// It is false when another live process holds it. Without a usable claim directory (a
// read-only sandbox) it claims nothing and is true with no path, leaving FreePort's own probe
// as the only check, as before claims existed.
func claimPort(p int) (string, bool) {
	dir := claimDir()
	if dir == "" {
		return "", true
	}
	path := filepath.Join(dir, strconv.Itoa(p))
	if create(path) {
		return path, true
	}
	if owner, ok := claimant(path); ok && (owner == os.Getpid() || alive(owner)) {
		return "", false
	}
	// The claimant has exited. One process takes the claim over: the one that creates the
	// takeover lock. A lock left behind by a crash only retires that one port.
	lock := path + ".takeover"
	if !create(lock) {
		return "", false
	}
	defer os.Remove(lock)
	if owner, ok := claimant(path); ok && alive(owner) {
		return "", false
	}
	if err := os.Remove(path); err != nil && !errors.Is(err, fs.ErrNotExist) {
		return "", false
	}
	return path, create(path)
}

// releaseClaim gives up a claim claimPort made, once the test that was handed the port has
// ended. It leaves a claim another process has taken over alone.
func releaseClaim(path string) {
	if owner, ok := claimant(path); path != "" && ok && owner == os.Getpid() {
		os.Remove(path)
	}
}

// create makes path exclusively, holding this process's pid; false if it exists.
func create(path string) bool {
	f, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o644)
	if err != nil {
		return false
	}
	defer f.Close()
	_, err = fmt.Fprint(f, os.Getpid())
	return err == nil
}

// claimant is the pid recorded in a claim file.
func claimant(path string) (int, bool) {
	b, err := os.ReadFile(path)
	if err != nil {
		return 0, false
	}
	pid, err := strconv.Atoi(strings.TrimSpace(string(b)))
	return pid, err == nil
}

// alive reports whether process pid exists (signal 0 checks without signalling). Where
// that cannot be asked, the claimant counts as gone, which only weakens the guard.
func alive(pid int) bool {
	proc, err := os.FindProcess(pid)
	if err != nil {
		return false
	}
	err = proc.Signal(syscall.Signal(0))
	return err == nil || errors.Is(err, syscall.EPERM)
}

// LockFixedPort holds an exclusive lock on a fixed port (one a test must use as is, such as
// the server's default 8080) for the rest of the test. It blocks while another process holds
// it, so tests of that port in concurrently running combos take turns. Unlike FreePort's
// claims it is released when the test ends. The lock file sits in the claim directory, so
// every process of this user shares it whatever its $TMPDIR; without that directory it locks
// nothing, as claimPort does.
func LockFixedPort(t testing.TB, port int) {
	t.Helper()
	dir := claimDir()
	if dir == "" {
		return
	}
	f, err := os.OpenFile(filepath.Join(dir, strconv.Itoa(port)+".lock"), os.O_CREATE|os.O_RDWR, 0o644)
	if err != nil {
		t.Fatal(err)
	}
	if err := lockExclusive(f); err != nil {
		f.Close()
		t.Fatal(err)
	}
	t.Cleanup(func() { f.Close() }) // closing the file releases the lock
}
