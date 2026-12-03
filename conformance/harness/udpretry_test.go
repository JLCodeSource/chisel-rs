package harness

import (
	"net"
	"testing"
	"time"
)

// fakeRelay answers datagrams on loopback following script: for the n-th
// datagram it receives (from 0) it sends script(n, pkt) back, in order; an
// empty result drops it (a lost datagram).
func fakeRelay(t *testing.T, script func(n int, pkt []byte) [][]byte) *net.UDPAddr {
	t.Helper()
	c, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1)})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { c.Close() })
	go func() {
		buf := make([]byte, 2048)
		for n := 0; ; n++ {
			k, peer, err := c.ReadFromUDP(buf)
			if err != nil {
				return
			}
			for _, reply := range script(n, append([]byte(nil), buf[:k]...)) {
				c.WriteToUDP(reply, peer)
			}
		}
	}()
	return c.LocalAddr().(*net.UDPAddr)
}

func udpClient(t *testing.T) *net.UDPConn {
	t.Helper()
	c, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1)})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { c.Close() })
	return c
}

// A lost datagram is re-sent: the reply to the second copy is returned.
func TestUDPRoundTripRetryResendsALostDatagram(t *testing.T) {
	relay := fakeRelay(t, func(n int, pkt []byte) [][]byte {
		if n == 0 {
			return nil
		}
		return [][]byte{pkt}
	})
	got, err := UDPRoundTripRetry(udpClient(t), relay, []byte("ping"), 2*time.Second, 50*time.Millisecond)
	if err != nil || string(got) != "ping" {
		t.Fatalf("got %q, %v", got, err)
	}
}

// A retried exchange can leave a late duplicate reply in flight, which the
// next exchange on the same socket would otherwise take as its own. Match
// discards replies its keep func rejects, and returns the reply's source
// (callers check it came from the relay).
func TestUDPRoundTripRetryMatchSkipsRejectedReplies(t *testing.T) {
	relay := fakeRelay(t, func(n int, pkt []byte) [][]byte {
		if n == 0 {
			return nil // lost: forces a re-send
		}
		return [][]byte{[]byte("stale"), pkt}
	})
	got, from, err := UDPRoundTripRetryMatch(udpClient(t), relay, []byte("fresh"), 2*time.Second, 50*time.Millisecond,
		func(reply []byte) bool { return string(reply) != "stale" })
	if err != nil || string(got) != "fresh" {
		t.Fatalf("got %q, %v", got, err)
	}
	if from.String() != relay.String() {
		t.Fatalf("from = %s, want the relay %s", from, relay)
	}
}

// With nothing kept, the window is spent and the read error returned.
func TestUDPRoundTripRetryMatchTimesOut(t *testing.T) {
	relay := fakeRelay(t, func(int, []byte) [][]byte { return [][]byte{[]byte("stale")} })
	start := time.Now()
	_, _, err := UDPRoundTripRetryMatch(udpClient(t), relay, []byte("x"), 300*time.Millisecond, 50*time.Millisecond,
		func([]byte) bool { return false })
	if e, ok := err.(net.Error); !ok || !e.Timeout() {
		t.Fatalf("err = %v, want a timeout", err)
	}
	if d := time.Since(start); d > 2*time.Second {
		t.Fatalf("took %s, want about the 300ms window", d)
	}
}
