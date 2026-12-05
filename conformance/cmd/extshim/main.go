// Command extshim stands in for the chisel-rs binary in the EXTENDED=1 conformance lane
// (decision 0005 §5): it runs the binary it was built for with --extended added right after
// the subcommand, so the unchanged parity suite drives every Rust side in extension mode.
//
// cmd/matrix builds it with -ldflags "-X 'main.target=<chisel-rs binary>'". On Unix it
// replaces itself with the target (exec), so signals, the pid and the exit status are the
// target's own.
package main

import (
	"fmt"
	"os"
)

// target is the chisel-rs binary, set at build time.
var target string

func main() {
	if target == "" {
		fmt.Fprintln(os.Stderr, "extshim: built without -X main.target")
		os.Exit(2)
	}
	code, err := run(target, withExtended(os.Args[1:]))
	if err != nil {
		fmt.Fprintln(os.Stderr, "extshim:", err)
		os.Exit(2)
	}
	os.Exit(code)
}

// withExtended adds --extended after a leading `server` or `client`; other command lines
// (--version, --help, an unknown command) are left as they are.
func withExtended(args []string) []string {
	if len(args) > 0 && (args[0] == "server" || args[0] == "client") {
		return append([]string{args[0], "--extended"}, args[1:]...)
	}
	return args
}
