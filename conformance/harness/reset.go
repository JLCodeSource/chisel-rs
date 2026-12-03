package harness

import (
	"net"
	"strconv"
	"sync"
	"testing"
)

// ResetProxy is a TCP proxy that can abort its current connections with a
// TCP RST (SO_LINGER 0) towards the client, so the client's read fails with
// "connection reset by peer" rather than a clean EOF.
type ResetProxy struct {
	Port int

	mu    sync.Mutex
	conns []*net.TCPConn // client-facing sides
}

// StartResetProxy listens on a free local port and forwards to target
// (host:port) until test cleanup.
func StartResetProxy(t testing.TB, target string) *ResetProxy {
	t.Helper()
	p := &ResetProxy{}
	addr := startListener(t, func(src net.Conn) {
		dst, err := net.Dial("tcp", target)
		if err != nil {
			src.Close()
			return
		}
		p.mu.Lock()
		p.conns = append(p.conns, src.(*net.TCPConn))
		p.mu.Unlock()
		pipe(src, dst)
	})
	_, port, _ := net.SplitHostPort(addr)
	p.Port, _ = strconv.Atoi(port)
	return p
}

// ResetExisting sends a RST to the client of every connection accepted so far.
func (p *ResetProxy) ResetExisting() {
	p.mu.Lock()
	defer p.mu.Unlock()
	for _, c := range p.conns {
		c.SetLinger(0)
		c.Close()
	}
	p.conns = nil
}
