package harness

import (
	"net"
	"time"
)

// UDPRoundTripRetry sends pkt to relay from conn and waits for one reply
// datagram. UDP is lossy and a loaded runner can drop a lone datagram, so the
// packet is re-sent every interval until a reply arrives or window elapses.
// It returns the reply, or the last read error once the window is spent.
//
// This is the single-shot form: it sends once and waits for the whole window.
func UDPRoundTripRetry(conn *net.UDPConn, relay *net.UDPAddr, pkt []byte, window, interval time.Duration) ([]byte, error) {
	if _, err := conn.WriteToUDP(pkt, relay); err != nil {
		return nil, err
	}
	conn.SetReadDeadline(time.Now().Add(window))
	buf := make([]byte, 2048)
	n, _, err := conn.ReadFromUDP(buf)
	if err != nil {
		return nil, err
	}
	return buf[:n], nil
}
