package ext_test

// Helpers shared by the extension suite's tests.

import (
	"fmt"
	"net"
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

// startUDPServer is a UDP server on loopback that answers each datagram with reply(datagram), if
// reply gives one, until test cleanup; its address.
func startUDPServer(t *testing.T, reply func(datagram []byte) []byte) *net.UDPAddr {
	t.Helper()
	c, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1)})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { c.Close() })
	go func() {
		buf := make([]byte, 65535)
		for {
			n, from, err := c.ReadFromUDP(buf)
			if err != nil {
				return
			}
			if out := reply(buf[:n]); out != nil {
				c.WriteToUDP(out, from)
			}
		}
	}()
	return c.LocalAddr().(*net.UDPAddr)
}
