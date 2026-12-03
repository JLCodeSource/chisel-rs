// Command ratchet checks conformance/results/<combo>.json (written by
// cmd/matrix) against conformance/expectations/<combo>.txt. It fails if an
// expected test did not pass (regression) or an unlisted test passed.
// With -update it first adds the unlisted tests that passed every run of at
// least two (COUNT=2) to the expectations files (see ratchet.Update), so only
// regressions and unproven passes are left to fail on.
// Run from the conformance directory.
package main

import (
	"flag"
	"fmt"
	"os"
	"path/filepath"

	"github.com/jpillora/chisel/conformance/matrix"
	"github.com/jpillora/chisel/conformance/ratchet"
)

func main() {
	update := flag.Bool("update", false, "add stable unlisted passes to the expectations files, then check")
	flag.Parse()
	if err := run(*update); err != nil {
		fmt.Fprintln(os.Stderr, "ratchet:", err)
		os.Exit(1)
	}
}

func run(update bool) error {
	subset := os.Getenv("RUN") != ""
	if subset && !update {
		fmt.Println("ratchet: RUN is set, subset runs are not gated")
		return nil
	}
	sel, err := matrix.FromEnv(os.Getenv)
	if err != nil {
		return err
	}
	if update && sel.ExcludeDir != "" {
		return fmt.Errorf("-update does not apply to a platform lane: it expects the Linux lists minus %s/<combo>.exclude; edit those (docs/conformance-platforms.md)", sel.ExcludeDir)
	}
	if update {
		changes, err := ratchet.Update(sel.ExpectDir, sel.ResultsDir, sel.Names())
		if err != nil {
			return err
		}
		for _, c := range sel.Names() {
			file := filepath.Join(sel.ExpectDir, c+".txt")
			for _, n := range changes[c].Added {
				fmt.Printf("ratchet: added %s to %s\n", n, file)
			}
			for _, n := range changes[c].Skipped {
				fmt.Printf("ratchet: not adding %s to %s: it ran once (rerun with COUNT=2)\n", n, file)
			}
		}
		if subset {
			fmt.Println("ratchet: RUN is set, subset runs are not gated")
			return nil
		}
	}
	return ratchet.VerifyExcluding(os.Stdout, sel.ExpectDir, sel.ExcludeDir, sel.ResultsDir, sel.Names())
}
