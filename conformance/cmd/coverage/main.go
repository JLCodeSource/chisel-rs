// Command coverage builds the Go chisel with coverage instrumentation, runs
// the conformance suite against it (go-go combo) and writes the gap report to
// conformance/coverage/ (see covreport.Generate).
package main

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"

	"github.com/jpillora/chisel/conformance/covreport"
)

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, "coverage:", err)
		os.Exit(1)
	}
}

func run() error {
	tmp, err := os.MkdirTemp("", "chisel-cover-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(tmp)
	bin := filepath.Join(tmp, "chisel")
	covDir := filepath.Join(tmp, "covdata")
	if err := os.Mkdir(covDir, 0o755); err != nil {
		return err
	}

	build := exec.Command("go", "build", "-cover", "-coverpkg=./...", "-o", bin, ".")
	build.Dir = ".."
	if err := sh(build); err != nil {
		return fmt.Errorf("build: %w", err)
	}

	// A failing suite still leaves useful coverage, so report it but go on.
	test := exec.Command("go", "test", "-count=1", ".")
	test.Env = append(os.Environ(), "GOCOVERDIR="+covDir, "CHISEL_SERVER_BIN="+bin, "CHISEL_CLIENT_BIN="+bin)
	if err := sh(test); err != nil {
		fmt.Fprintln(os.Stderr, "coverage: conformance suite failed:", err)
	}

	return covreport.Generate(covDir, "coverage", func(args ...string) (string, error) {
		out, err := exec.Command("go", append([]string{"tool", "covdata"}, args...)...).Output()
		return string(out), err
	})
}

func sh(c *exec.Cmd) error {
	c.Stdout, c.Stderr = os.Stdout, os.Stderr
	return c.Run()
}
