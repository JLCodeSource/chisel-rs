package harness

import (
	"context"
	"encoding/binary"
	"fmt"
	"io"
	"net"
	"strconv"
	"testing"
	"time"
)

// SocksConnect performs a SOCKS5 (no auth) CONNECT to target ("host:port")
// through the proxy at proxyAddr and returns the established connection. A
// failed CONNECT yields an error mentioning the SOCKS reply code.
func SocksConnect(proxyAddr, target string) (net.Conn, error) {
	host, portStr, err := net.SplitHostPort(target)
	if err != nil {
		return nil, err
	}
	port, err := strconv.Atoi(portStr)
	if err != nil {
		return nil, err
	}
	c, err := net.DialTimeout("tcp", proxyAddr, 5*time.Second)
	if err != nil {
		return nil, err
	}
	c.SetDeadline(time.Now().Add(5 * time.Second))
	fail := func(err error) (net.Conn, error) { c.Close(); return nil, err }

	if _, err := c.Write([]byte{5, 1, 0}); err != nil {
		return fail(err)
	}
	greet := make([]byte, 2)
	if _, err := io.ReadFull(c, greet); err != nil {
		return fail(fmt.Errorf("socks greeting: %w", err))
	}
	if greet[0] != 5 || greet[1] != 0 {
		return fail(fmt.Errorf("socks greeting: unexpected reply %v", greet))
	}

	req := []byte{5, 1, 0}
	if ip := net.ParseIP(host); ip != nil && ip.To4() != nil {
		req = append(req, 1)
		req = append(req, ip.To4()...)
	} else if ip != nil {
		req = append(req, 4)
		req = append(req, ip.To16()...)
	} else {
		req = append(req, 3, byte(len(host)))
		req = append(req, host...)
	}
	req = binary.BigEndian.AppendUint16(req, uint16(port))
	if _, err := c.Write(req); err != nil {
		return fail(err)
	}

	head := make([]byte, 4)
	if _, err := io.ReadFull(c, head); err != nil {
		return fail(fmt.Errorf("socks connect: %w", err))
	}
	if head[1] != 0 {
		return fail(fmt.Errorf("socks connect: reply code %d", head[1]))
	}
	var rest int
	switch head[3] {
	case 1:
		rest = 4 + 2
	case 4:
		rest = 16 + 2
	case 3:
		l := make([]byte, 1)
		if _, err := io.ReadFull(c, l); err != nil {
			return fail(err)
		}
		rest = int(l[0]) + 2
	default:
		return fail(fmt.Errorf("socks connect: bad address type %d in reply", head[3]))
	}
	if _, err := io.ReadFull(c, make([]byte, rest)); err != nil {
		return fail(err)
	}
	c.SetDeadline(time.Time{})
	return c, nil
}

// SocksDialContext returns a DialContext (for http.Transport) that dials
// through the SOCKS5 proxy at proxyAddr.
func SocksDialContext(proxyAddr string) func(context.Context, string, string) (net.Conn, error) {
	return func(_ context.Context, _, addr string) (net.Conn, error) {
		return SocksConnect(proxyAddr, addr)
	}
}

// SocksUDP is a SOCKS5 UDP ASSOCIATE (RFC 1928 §7) with the proxy at the address it was made
// with: datagrams sent through it, and the replies with the address they came from.
type SocksUDP struct {
	ctrl  net.Conn
	conn  *net.UDPConn
	relay *net.UDPAddr
}

// SocksUDPAssociate opens a UDP association (no auth) with the SOCKS5 proxy at proxyAddr. The
// association lasts until test cleanup.
func SocksUDPAssociate(t testing.TB, proxyAddr string) *SocksUDP {
	t.Helper()
	ctrl, err := net.DialTimeout("tcp", proxyAddr, 5*time.Second)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { ctrl.Close() })
	ctrl.SetDeadline(time.Now().Add(5 * time.Second))
	if _, err := ctrl.Write([]byte{5, 1, 0}); err != nil {
		t.Fatal(err)
	}
	greet := make([]byte, 2)
	if _, err := io.ReadFull(ctrl, greet); err != nil || greet[0] != 5 || greet[1] != 0 {
		t.Fatalf("socks greeting: %v %v", greet, err)
	}
	if _, err := ctrl.Write([]byte{5, 3, 0, 1, 0, 0, 0, 0, 0, 0}); err != nil {
		t.Fatal(err)
	}
	reply := make([]byte, 10)
	if _, err := io.ReadFull(ctrl, reply); err != nil {
		t.Fatalf("udp associate reply: %v", err)
	}
	if reply[1] != 0 || reply[3] != 1 {
		t.Fatalf("udp associate: reply %v", reply)
	}
	ctrl.SetDeadline(time.Time{})
	relay := &net.UDPAddr{IP: net.IP(reply[4:8]), Port: int(binary.BigEndian.Uint16(reply[8:10]))}
	if relay.IP.IsUnspecified() {
		relay.IP = net.IPv4(127, 0, 0, 1)
	}
	conn, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1)})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { conn.Close() })
	return &SocksUDP{ctrl: ctrl, conn: conn, relay: relay}
}

// RoundTrip sends payload to dst through the proxy and returns the next reply: the address it
// says it came from, and its payload. It fails the test if none arrives in 10 s.
func (s *SocksUDP) RoundTrip(t testing.TB, dst *net.UDPAddr, payload []byte) (*net.UDPAddr, []byte) {
	t.Helper()
	pkt := append([]byte{0, 0, 0, 1}, dst.IP.To4()...)
	pkt = binary.BigEndian.AppendUint16(pkt, uint16(dst.Port))
	pkt = append(pkt, payload...)
	if _, err := s.conn.WriteToUDP(pkt, s.relay); err != nil {
		t.Fatal(err)
	}
	buf := make([]byte, 64*1024)
	s.conn.SetReadDeadline(time.Now().Add(10 * time.Second))
	n, _, err := s.conn.ReadFromUDP(buf)
	if err != nil {
		t.Fatalf("no reply through the socks proxy to %s: %v", dst, err)
	}
	if n < 10 || buf[2] != 0 || buf[3] != 1 {
		t.Fatalf("malformed socks udp reply: % x", buf[:min(n, 16)])
	}
	from := &net.UDPAddr{IP: net.IP(append([]byte{}, buf[4:8]...)), Port: int(binary.BigEndian.Uint16(buf[8:10]))}
	return from, append([]byte{}, buf[10:n]...)
}
