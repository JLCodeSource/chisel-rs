package harness

import (
	"io"
	"net"
	"net/http"
	"sync"
	"testing"

	"github.com/gorilla/websocket"
)

// held keeps the connections a stalling server accepts open, untouched, until
// test cleanup closes them all.
type held struct {
	mu    sync.Mutex
	conns []io.Closer
}

func (h *held) add(c io.Closer) {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.conns = append(h.conns, c)
}

func (h *held) count() int {
	h.mu.Lock()
	defer h.mu.Unlock()
	return len(h.conns)
}

func (h *held) closeAll() {
	h.mu.Lock()
	defer h.mu.Unlock()
	for _, c := range h.conns {
		c.Close()
	}
}

// listenLocal listens on a free 127.0.0.1 port, closed at test cleanup.
func listenLocal(t testing.TB) net.Listener {
	t.Helper()
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { l.Close() })
	return l
}

// StartSilentListener starts a TCP listener that accepts connections and
// never reads or writes (until test cleanup); it returns its port. It stands
// in for a server that stalls the client's handshake.
func StartSilentListener(t testing.TB) int {
	t.Helper()
	h := &held{}
	t.Cleanup(h.closeAll) // cleanups run last-first: the listener closes before its connections
	l := listenLocal(t)
	go func() {
		for {
			c, err := l.Accept()
			if err != nil {
				return
			}
			h.add(c)
		}
	}()
	return l.Addr().(*net.TCPAddr).Port
}

// StartStalledWSServer starts a server that completes the chisel WebSocket
// upgrade and then never reads or writes (until test cleanup), so the client's
// SSH handshake stalls. It returns its port and how many upgrades it has served.
func StartStalledWSServer(t testing.TB) (port int, upgrades func() int) {
	t.Helper()
	l := listenLocal(t)
	h := &held{}
	up := websocket.Upgrader{Subprotocols: []string{Subprotocol}}
	srv := &http.Server{Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if ws, err := up.Upgrade(w, r, nil); err == nil {
			h.add(ws)
		}
	})}
	go srv.Serve(l)
	t.Cleanup(func() { srv.Close(); h.closeAll() })
	return l.Addr().(*net.TCPAddr).Port, h.count
}
