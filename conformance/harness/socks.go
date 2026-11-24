package harness

import (
	"context"
	"encoding/binary"
	"fmt"
	"io"
	"net"
	"strconv"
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
