package harness

import (
	"net"
	"time"
)

// UDPRoundTripRetry sends pkt to relay from conn and waits for one reply
// datagram. UDP is lossy and a loaded runner can drop a lone datagram, so the
// packet is re-sent every interval until a reply arrives or window elapses.
// It returns the reply, or the last read error once the window is spent.
func UDPRoundTripRetry(conn *net.UDPConn, relay *net.UDPAddr, pkt []byte, window, interval time.Duration) ([]byte, error) {
	deadline := time.Now().Add(window)
	buf := make([]byte, 2048)
	for {
		if _, err := conn.WriteToUDP(pkt, relay); err != nil {
			return nil, err
		}
		wait := time.Now().Add(interval)
		if wait.After(deadline) {
			wait = deadline
		}
		conn.SetReadDeadline(wait)
		n, _, err := conn.ReadFromUDP(buf)
		if err == nil {
			return buf[:n], nil
		}
		if e, ok := err.(net.Error); !ok || !e.Timeout() || !time.Now().Before(deadline) {
			return nil, err
		}
	}
}
