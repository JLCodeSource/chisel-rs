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
	lane := matrix.LaneFor(os.Getenv)
	names, err := matrix.SelectNames(os.Getenv("COMBO"))
	if err != nil {
		fmt.Fprintln(os.Stderr, "ratchet:", err)
		os.Exit(1)
	}
	if err := ratchet.Verify(os.Stdout, lane.ExpectDir, lane.ResultsDir, names); err != nil {
		fmt.Fprintln(os.Stderr, "ratchet:", err)
		os.Exit(1)
	}
}
