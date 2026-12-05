package tunnel

import (
	"net"
	"strconv"
	"testing"
)

// socksTestPort reserves a 127.0.0.1 port for a udpsocks test proxy, taking
// candidate TCP listeners from listen until one is also free for UDP.
func socksTestPort(t *testing.T, listen func() (net.Listener, error)) string {
	t.Helper()
	for range 100 {
		listener, err := listen()
		if err != nil {
			t.Fatal(err)
		}
		udp, err := net.ListenPacket("udp", listener.Addr().String())
		listener.Close()
		if err != nil {
			continue
		}
		udp.Close()
		return strconv.Itoa(listener.Addr().(*net.TCPAddr).Port)
	}
	t.Fatal("no port free for both TCP and UDP")
	return ""
}

func listenSocksTestPort() (net.Listener, error) { return net.Listen("tcp", "127.0.0.1:0") }

// udpsocks binds UDP on its TCP port number. A port free for TCP can still
// hold an unrelated UDP socket (seen on windows-latest), and the proxy then
// runs TCP-only, so the reserved port must be free for both.
func TestSocksTestPortIsFreeForUDP(t *testing.T) {
	held, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1)})
	if err != nil {
		t.Fatal(err)
	}
	defer held.Close()
	// Offer the UDP-held port first, as a TCP listener already bound to it.
	tcpOnly, err := net.Listen("tcp", held.LocalAddr().String())
	if err != nil {
		t.Skipf("held UDP port is not free for TCP: %v", err)
	}
	listen := func() (net.Listener, error) {
		if l := tcpOnly; l != nil {
			tcpOnly = nil
			return l, nil
		}
		return listenSocksTestPort()
	}
	port := socksTestPort(t, listen)
	udp, err := net.ListenPacket("udp", net.JoinHostPort("127.0.0.1", port))
	if err != nil {
		t.Fatalf("reserved port %s is not free for UDP: %v", port, err)
	}
	udp.Close()
}
