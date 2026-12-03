// Command ratchet checks conformance/results/<combo>.json (written by
// cmd/matrix) against conformance/expectations/<combo>.txt. It fails if an
// expected test did not pass (regression) or an unlisted test passed.
// Run from the conformance directory.
package main

import (
	"fmt"
	"os"

	"github.com/jpillora/chisel/conformance/matrix"
	"github.com/jpillora/chisel/conformance/ratchet"
)

func main() {
	if os.Getenv("RUN") != "" {
		fmt.Println("ratchet: RUN is set, subset runs are not gated")
		return
	}
	sel, err := matrix.FromEnv(os.Getenv)
	if err == nil {
		err = ratchet.Verify(os.Stdout, sel.ExpectDir, sel.ResultsDir, sel.Names())
	}
	if err != nil {
		fmt.Fprintln(os.Stderr, "ratchet:", err)
		os.Exit(1)
	}
}
