package harness

import (
	"testing"
	"time"
)

// Result is the outcome of a process run to completion by Run.
type Result struct {
	Stdout string
	Stderr string
	Code   int // exit code, -1 if killed by a signal
}

// Run executes c to completion (or fails the test after timeout) and returns
// stdout and stderr separately, for asserting on help text and exit codes.
func Run(t testing.TB, c Cmd, timeout time.Duration) Result {
	t.Helper()
	t.Fatal("harness.Run not implemented")
	return Result{}
}
