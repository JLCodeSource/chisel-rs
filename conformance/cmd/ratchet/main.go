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
	var names []string
	for _, c := range matrix.Combos() {
		names = append(names, c.Name())
	}
	if err := ratchet.Verify(os.Stdout, "expectations", "results", names); err != nil {
		fmt.Fprintln(os.Stderr, "ratchet:", err)
		os.Exit(1)
	}
}
