package harness

import (
	"fmt"
	"net"
	"testing"
	"time"
)

// Restart frees the server's port between stopping it and starting the new one. Something
// else that holds the port for a moment then (crs-ifh reproduced it by holding the port for
// 200 ms) makes the new server exit with "address already in use", and the test fails for a
// reason it does not check (crs-53e). Restart must wait the moment out.
func TestRestartWaitsOutABrieflyHeldPort(t *testing.T) {
	srv := StartServer(t)
	srv.Stop()
	l, err := net.Listen("tcp", fmt.Sprintf("0.0.0.0:%d", srv.Port))
	if err != nil {
		t.Fatal(err)
	}
	go func() {
		time.Sleep(300 * time.Millisecond)
		l.Close()
	}()
	srv.Restart(t)
	WaitPort(t, srv.Addr(), PortWait)
}
