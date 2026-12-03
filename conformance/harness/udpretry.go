package harness

import (
	"errors"
	"net"
	"time"
)

// UDPRoundTripRetry sends pkt to relay from conn and waits for one reply
// datagram. UDP is lossy and a loaded runner can drop a lone datagram, so the
// packet is re-sent every interval until a reply arrives or window elapses.
// It returns the reply, or the last read error once the window is spent.
func UDPRoundTripRetry(conn *net.UDPConn, relay *net.UDPAddr, pkt []byte, window, interval time.Duration) ([]byte, error) {
	reply, _, err := UDPRoundTripRetryMatch(conn, relay, pkt, window, interval, nil)
	return reply, err
}

// UDPRoundTripRetryMatch is UDPRoundTripRetry that also returns the reply's
// source, and discards replies for which keep (if not nil) returns false:
// once a datagram has been re-sent, a reply that was only late arrives after
// the exchange it belonged to, and the next exchange on conn must not take it
// as its own. A discarded reply does not trigger a re-send; reading goes on
// until the interval ends.
func UDPRoundTripRetryMatch(conn *net.UDPConn, relay *net.UDPAddr, pkt []byte, window, interval time.Duration, keep func(reply []byte) bool) ([]byte, *net.UDPAddr, error) {
	deadline := time.Now().Add(window)
	buf := make([]byte, 65535)
	for {
		if _, err := conn.WriteToUDP(pkt, relay); err != nil {
			return nil, nil, err
		}
		wait := time.Now().Add(interval)
		if wait.After(deadline) {
			wait = deadline
		}
		conn.SetReadDeadline(wait)
		for {
			n, from, err := conn.ReadFromUDP(buf)
			if err != nil {
				if e, ok := err.(net.Error); !ok || !e.Timeout() || !time.Now().Before(deadline) {
					return nil, nil, err
				}
				break // interval over: re-send
			}
			if keep == nil || keep(buf[:n]) {
				return append([]byte(nil), buf[:n]...), from, nil
			}
		}
	}
}

// QuietRoundTrips performs rounds retried round trips of pkt via relay. The
// caller's flood is expected to be running; floodActive reports whether it
// still is: a reply that arrives after the flood ended does not count, since
// an association blocked for the whole flood would otherwise pass once it
// ends. Lost datagrams are retried within the window as UDPRoundTripRetry does.
func QuietRoundTrips(conn *net.UDPConn, relay *net.UDPAddr, pkt []byte, rounds int, window, interval time.Duration, floodActive func() bool) error {
	for range rounds {
		if _, err := UDPRoundTripRetry(conn, relay, pkt, window, interval); err != nil {
			return err
		}
		if !floodActive() {
			return errors.New("reply arrived only after the flood ended")
		}
		time.Sleep(5 * time.Millisecond)
	}
	return nil
}
