//go:build windows

package main

import (
	"errors"
	"os"
	"os/exec"
)

// run starts target with this process's standard streams and returns its exit status:
// Windows has no exec. The extension lanes run on Linux only.
func run(target string, args []string) (int, error) {
	cmd := exec.Command(target, args...)
	cmd.Stdin, cmd.Stdout, cmd.Stderr = os.Stdin, os.Stdout, os.Stderr
	err := cmd.Run()
	var exit *exec.ExitError
	if errors.As(err, &exit) {
		return exit.ExitCode(), nil
	}
	return 0, err
}
