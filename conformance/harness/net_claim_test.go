package harness

import (
	"fmt"
	"math/rand/v2"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"testing"
)

// Two suites on one machine (two worktrees' `make ratchet`, or a worker's and the
// orchestrator's) get the same CHISEL_PORT_RANGE per combo, and FreePort's "never
// returned before" bookkeeping is per process, so both can hand out the same port: one
// suite's client then finds it taken ("Client cannot listen", crs-6pq). FreePort must
// skip a port that another live process has claimed.

// freePair finds p such that p and p+1 are both free, outside the kernel's ephemeral range so
// that no kernel-chosen bind takes them while the test uses them (crs-ks5).
func freePair(t *testing.T) int {
	t.Helper()
	elo, ehi := ephemeralRange()
	for range 1000 {
		p := defaultPortLo + rand.IntN(defaultPortHi-defaultPortLo)
		if p+1 >= elo && p <= ehi {
			continue
		}
		if l, ok := probe(p); ok {
			l.Close()
			if l, ok := probe(p + 1); ok {
				l.Close()
				return p
			}
		}
	}
	t.Fatal("no free port pair")
	return 0
}

func writeClaim(t *testing.T, dir string, port, pid int) {
	t.Helper()
	path := filepath.Join(dir, strconv.Itoa(port))
	if err := os.WriteFile(path, []byte(strconv.Itoa(pid)), 0o644); err != nil {
		t.Fatal(err)
	}
}

// deadPid is the pid of a process that has exited.
func deadPid(t *testing.T) int {
	t.Helper()
	cmd := exec.Command(os.Args[0], "-test.run=^$")
	if err := cmd.Run(); err != nil {
		t.Fatal(err)
	}
	return cmd.Process.Pid
}

// conformance:tags mvp
func TestFreePortSkipsPortsClaimedByAnotherLiveProcess(t *testing.T) {
	dir := t.TempDir()
	t.Setenv("CHISEL_PORT_CLAIMS", dir)
	// Random picks from a two-port range: without claims, ten rounds all avoiding the
	// claimed port by luck is a 1-in-1024 chance.
	for range 10 {
		p := freePair(t)
		writeClaim(t, dir, p, os.Getppid()) // the go tool: alive for the whole test
		t.Setenv("CHISEL_PORT_RANGE", fmt.Sprintf("%d-%d", p, p+1))
		if got := FreePort(t); got != p+1 {
			t.Fatalf("FreePort returned %d, which another live process claimed", got)
		}
	}
}

// conformance:tags mvp
func TestFreePortReclaimsAPortWhoseClaimantHasExited(t *testing.T) {
	dir := t.TempDir()
	t.Setenv("CHISEL_PORT_CLAIMS", dir)
	p := freePair(t)
	writeClaim(t, dir, p, deadPid(t))
	t.Setenv("CHISEL_PORT_RANGE", fmt.Sprintf("%d-%d", p, p))
	if got := FreePort(t); got != p {
		t.Fatalf("FreePort returned %d, want the stale-claimed %d", got, p)
	}
	b, err := os.ReadFile(filepath.Join(dir, strconv.Itoa(p)))
	if err != nil || string(b) != strconv.Itoa(os.Getpid()) {
		t.Fatalf("claim file holds %q (%v), want this process's pid", b, err)
	}
}

// Outside the matrix (no CHISEL_PORT_RANGE) FreePort asks the kernel for a port, and the
// kernel may hand back one it handed out moments ago: `local, remote := FreePort(t),
// FreePort(t)` could then be one port. FreePort promises a port it has not returned before.
//
// conformance:tags mvp
func TestFreePortWithoutARangeNeverRepeatsAPort(t *testing.T) {
	t.Setenv("CHISEL_PORT_RANGE", "")
	t.Setenv("CHISEL_PORT_CLAIMS", t.TempDir())
	seen := map[int]bool{}
	for range 3000 {
		p := FreePort(t)
		if seen[p] {
			t.Fatalf("FreePort returned %d twice", p)
		}
		seen[p] = true
	}
}
