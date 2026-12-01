// Command summary prints failing tests (with their first error line) and the
// ratchet's findings per combo, from conformance/results and
// conformance/expectations. Run from the conformance directory. When
// GITHUB_STEP_SUMMARY is set the report is appended there too. It never fails
// on test failures: the ratchet command is the gate.
package main

import (
	"fmt"
	"io"
	"os"

	"github.com/jpillora/chisel/conformance/matrix"
	"github.com/jpillora/chisel/conformance/summary"
)

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, "summary:", err)
		os.Exit(1)
	}
}

func run() error {
	combos, err := matrix.SelectCombos(os.Getenv("COMBO"))
	if err != nil {
		return err
	}
	var names []string
	for _, c := range combos {
		names = append(names, c.Name())
	}
	w := io.Writer(os.Stdout)
	if p := os.Getenv("GITHUB_STEP_SUMMARY"); p != "" {
		f, err := os.OpenFile(p, os.O_APPEND|os.O_WRONLY|os.O_CREATE, 0o644)
		if err != nil {
			return err
		}
		defer f.Close()
		fmt.Fprintln(f, "## Conformance results")
		w = io.MultiWriter(os.Stdout, f)
	}
	return summary.Render(w, "expectations", "results", names)
}
