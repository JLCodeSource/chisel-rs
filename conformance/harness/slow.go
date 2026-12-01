package harness

import (
	"os"
	"testing"
)

// RequireSlow skips the test unless the slow lane is enabled (CHISEL_SLOW=1,
// set by `SLOW=1 make ratchet`). Tests that need real default-length waits
// (25s keepalive, ...) call it first; see docs/slow-lane.md.
func RequireSlow(t testing.TB) {
	t.Helper()
	if os.Getenv("CHISEL_SLOW") == "" {
		t.Skip("slow lane only: run with SLOW=1 (docs/slow-lane.md)")
	}
}
