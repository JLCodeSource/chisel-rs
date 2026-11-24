package harness

import "testing"

// StartSilentListener starts a TCP listener that accepts connections and
// never reads or writes (until test cleanup); it returns its port. It stands
// in for a server that stalls the client's handshake.
func StartSilentListener(t testing.TB) int {
	t.Helper()
	t.Fatal("harness.StartSilentListener not implemented")
	return 0
}
