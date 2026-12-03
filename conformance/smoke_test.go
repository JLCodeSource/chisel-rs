package conformance_test

import (
	"fmt"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// conformance:tags mvp
func TestSmokeLocalTCPForward(t *testing.T) {
	echo := harness.StartEcho(t)
	_ = echo
	srvPort := harness.FreePort(t)
	local := harness.FreePort(t)
	harness.Spawn(t, harness.Cmd{
		Bin:  harness.ServerBin(t),
		Args: []string{"server", "--port", fmt.Sprint(srvPort)},
	}).WaitLog(t, "Listening", harness.StartWait)
	harness.Spawn(t, harness.Cmd{
		Bin:  harness.ClientBin(t),
		Args: []string{"client", fmt.Sprintf("127.0.0.1:%d", srvPort), fmt.Sprintf("127.0.0.1:%d:%s", local, echo)},
	}).WaitLog(t, "Connected", 10*time.Second)
	localAddr := fmt.Sprintf("127.0.0.1:%d", local)
	harness.WaitPort(t, localAddr, 5*time.Second)
	harness.AssertRoundTrip(t, localAddr)
}
