package conformance_test

import (
	"fmt"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// When the server goes away the client logs "Disconnected"; with
// --max-retry-count 0 it gives up at once and exits non-zero
// (client/client_connect.go connectionLoop: "Give up", "connection attempts
// exhausted").
//
// conformance:tags mvp
func TestClientExitsWhenServerDropsAndRetriesExhausted(t *testing.T) {
	srv := harness.StartServer(t)
	echo := harness.StartEcho(t)
	remote := fmt.Sprintf("127.0.0.1:%d:%s", harness.FreePort(t), echo)
	client := harness.StartClient(t, srv.Via("--max-retry-count", "0"), remote)
	srv.Stop()
	code := client.WaitExit(t, 5*time.Second)
	if code == 0 {
		t.Fatalf("client exited 0, want non-zero:\n%s", client.Logs())
	}
	client.WaitLog(t, "Disconnected", time.Second)
}
