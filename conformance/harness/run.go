package harness

import (
	"bytes"
	"context"
	"errors"
	"os"
	"os/exec"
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
	ctx, cancel := context.WithTimeout(context.Background(), timeout)
	defer cancel()
	cmd := exec.CommandContext(ctx, c.Bin, c.Args...)
	cmd.Env = append(os.Environ(), c.Env...)
	cmd.Dir = c.Dir
	var out, errb bytes.Buffer
	cmd.Stdout, cmd.Stderr = &out, &errb
	err := cmd.Run()
	if ctx.Err() != nil {
		t.Fatalf("%s %v still running after %s\nstdout: %s\nstderr: %s", c.Bin, c.Args, timeout, out.String(), errb.String())
	}
	var exit *exec.ExitError
	if err != nil && !errors.As(err, &exit) {
		t.Fatalf("run %s: %v", c.Bin, err)
	}
	return Result{Stdout: out.String(), Stderr: errb.String(), Code: cmd.ProcessState.ExitCode()}
}

// RunClient runs `chisel client --max-retry-count 0 args...` to completion:
// for clients expected to fail (or give up) rather than hold a tunnel open.
func RunClient(t testing.TB, args ...string) Result {
	t.Helper()
	return Run(t, Cmd{Bin: ClientBin(t), Args: append([]string{"client", "--max-retry-count", "0"}, args...)}, 20*time.Second)
}
