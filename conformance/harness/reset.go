package harness

import (
	"net"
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
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	p := &ResetProxy{Port: l.Addr().(*net.TCPAddr).Port}
	t.Cleanup(func() { l.Close() })
	go func() {
		for {
			src, err := l.Accept()
			if err != nil {
				return
			}
			dst, err := net.Dial("tcp", target)
			if err != nil {
				src.Close()
				continue
			}
			p.mu.Lock()
			p.conns = append(p.conns, src.(*net.TCPConn))
			p.mu.Unlock()
			go pipe(src, dst)
		}
	}()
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
