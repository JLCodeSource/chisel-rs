package ext_test

// Helpers shared by the extension suite's tests.

import (
	"fmt"
	"testing"

	"github.com/jpillora/chisel/conformance/harness"
)

// echoRemote is a forward remote from a free local port to a new echo server, and that port's
// address.
func echoRemote(t *testing.T) (remote, local string) {
	t.Helper()
	local = fmt.Sprintf("127.0.0.1:%d", harness.FreePort(t))
	return local + ":" + harness.StartEcho(t), local
}
