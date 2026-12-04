package harness

import (
	"net"
	"strconv"
	"sync"
	"testing"
)

// ResetProxy is a TCP proxy that can abort its current connections with a
// TCP RST (SO_LINGER 0) towards the client, so the client's read fails with
// "connection reset by peer" rather than a clean EOF. Down and Up take the
// server away and bring it back while the proxy keeps its port, unlike stopping
// and restarting the server, whose freed port anything on the machine can take
// before the restart binds it again (crs-ifh).
type ResetProxy struct {
	Port int

	mu    sync.Mutex
	down  bool           // reset each new connection instead of forwarding it
	conns []*net.TCPConn // client-facing sides
}

// StartResetProxy listens on a free local port and forwards to target
// (host:port) until test cleanup.
func StartResetProxy(t testing.TB, target string) *ResetProxy {
	t.Helper()
	p := &ResetProxy{}
	addr := StartTCP(t, func(src net.Conn) {
		p.mu.Lock()
		if p.down {
			p.mu.Unlock()
			Reset(src)
			return
		}
		p.conns = append(p.conns, src.(*net.TCPConn))
		p.mu.Unlock()
		dst, err := net.Dial("tcp", target)
		if err != nil {
			src.Close()
			return
		}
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
	p.resetLocked()
}

// Down makes the target look gone: every current connection is reset, and so is
// each new one as soon as it is accepted, until Up.
func (p *ResetProxy) Down() {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.down = true
	p.resetLocked()
}

// Up forwards new connections to the target again.
func (p *ResetProxy) Up() {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.down = false
}

func (p *ResetProxy) resetLocked() {
	for _, c := range p.conns {
		Reset(c)
	}
	p.conns = nil
}

// Reset closes c with SO_LINGER 0 when it is a TCP connection, so its peer's
// next read fails with "connection reset by peer" rather than a clean EOF.
func Reset(c net.Conn) {
	if tc, ok := c.(*net.TCPConn); ok {
		tc.SetLinger(0)
	}
	c.Close()
}
