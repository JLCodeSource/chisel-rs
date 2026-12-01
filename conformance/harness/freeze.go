package harness

import (
	"io"
	"net"
	"sync"
	"sync/atomic"
	"testing"
)

// FreezableProxy is a TCP proxy that can silently blackhole its current
// connections: data is discarded without closing them, so neither end sees a
// FIN or RST. It simulates a dead path (OS sleep/wake, NAT timeout). Connections
// made after FreezeExisting are unaffected, so reconnects succeed.
type FreezableProxy struct {
	Port int

	mu     sync.Mutex
	frozen []*atomic.Bool // one flag per connection pair
}

// StartFreezableProxy listens on a free local port and forwards to target
// (host:port) until test cleanup.
func StartFreezableProxy(t testing.TB, target string) *FreezableProxy {
	t.Helper()
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	p := &FreezableProxy{Port: l.Addr().(*net.TCPAddr).Port}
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
			f := &atomic.Bool{}
			p.mu.Lock()
			p.frozen = append(p.frozen, f)
			p.mu.Unlock()
			go copyUnlessFrozen(dst, src, f)
			go copyUnlessFrozen(src, dst, f)
		}
	}()
	return p
}

// FreezeExisting blackholes every connection accepted so far.
func (p *FreezableProxy) FreezeExisting() {
	p.mu.Lock()
	defer p.mu.Unlock()
	for _, f := range p.frozen {
		f.Store(true)
	}
	p.frozen = nil
}

func copyUnlessFrozen(dst, src net.Conn, frozen *atomic.Bool) {
	defer src.Close()
	defer dst.Close()
	buf := make([]byte, 32*1024)
	for {
		n, err := src.Read(buf)
		if err != nil {
			return
		}
		if frozen.Load() {
			continue
		}
		if _, err := dst.Write(buf[:n]); err != nil && err != io.ErrShortWrite {
			return
		}
	}
}
