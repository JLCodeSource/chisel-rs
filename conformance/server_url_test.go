package conformance

import (
	"fmt"
	"net"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// Go never uses credentials in the server URL: gorilla/websocket refuses a URL with userinfo
// ("User name and password are not allowed in websocket URIs", client.go), and chisel keeps the
// userinfo when it swaps http for ws, so every dial of http://user:pass@host fails and the
// client gives up under --max-retry-count 0. The client's credentials are --auth's alone
// (client/client.go:184). Observable and stable: the client exits non-zero, never connects,
// and the server never sees a session. The error text is not asserted.
//
// conformance:tags mvp
func TestClientRefusesCredentialsInTheServerURL(t *testing.T) {
	srv := harness.StartServer(t)
	echo := harness.StartEcho(t)
	local := harness.FreePort(t)
	remote := fmt.Sprintf("127.0.0.1:%d:%s", local, echo)
	client := harness.SpawnClient(t, srv.At("http://alice:secret@127.0.0.1").Via("--max-retry-count", "0"), remote)
	if code := client.WaitExit(t, 10*time.Second); code == 0 {
		t.Fatalf("client exited 0, want non-zero:\n%s", client.Logs())
	}
	if strings.Contains(client.Logs(), "Connected") {
		t.Fatalf("client connected through a URL with credentials:\n%s", client.Logs())
	}
	if strings.Contains(srv.Logs(), ": Open") {
		t.Fatalf("the server saw a session from a URL with credentials:\n%s", srv.Logs())
	}
	if c, err := net.DialTimeout("tcp", fmt.Sprintf("127.0.0.1:%d", local), time.Second); err == nil {
		c.Close()
		t.Fatalf("a tunnel is up on %d", local)
	}
}
