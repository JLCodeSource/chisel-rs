package harness

import (
	"net"
	"net/http"
	"sync"
	"testing"

	"github.com/gorilla/websocket"
)

// StartSilentListener starts a TCP listener that accepts connections and
// never reads or writes (until test cleanup); it returns its port. It stands
// in for a server that stalls the client's handshake.
func StartSilentListener(t testing.TB) int {
	t.Helper()
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	var mu sync.Mutex
	var conns []net.Conn
	go func() {
		for {
			c, err := l.Accept()
			if err != nil {
				return
			}
			mu.Lock()
			conns = append(conns, c)
			mu.Unlock()
		}
	}()
	t.Cleanup(func() {
		l.Close()
		mu.Lock()
		defer mu.Unlock()
		for _, c := range conns {
			c.Close()
		}
	})
	return l.Addr().(*net.TCPAddr).Port
}

// StartStalledWSServer starts a server that completes the chisel WebSocket
// upgrade and then never reads or writes (until test cleanup), so the client's
// SSH handshake stalls. It returns its port and how many upgrades it has served.
func StartStalledWSServer(t testing.TB) (port int, upgrades func() int) {
	t.Helper()
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	var mu sync.Mutex
	var held []*websocket.Conn
	up := websocket.Upgrader{Subprotocols: []string{"chisel-v3"}}
	srv := &http.Server{Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		ws, err := up.Upgrade(w, r, nil)
		if err != nil {
			return
		}
		mu.Lock()
		held = append(held, ws)
		mu.Unlock()
	})}
	go srv.Serve(l)
	t.Cleanup(func() {
		srv.Close()
		mu.Lock()
		defer mu.Unlock()
		for _, ws := range held {
			ws.Close()
		}
	})
	return l.Addr().(*net.TCPAddr).Port, func() int {
		mu.Lock()
		defer mu.Unlock()
		return len(held)
	}
}
