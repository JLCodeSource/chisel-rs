package harness

import (
	"crypto/ed25519"
	"crypto/rand"
	"fmt"
	"net"
	"net/http"
	"sync/atomic"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	"golang.org/x/crypto/ssh"
)

// FakeServer is a minimal chisel server peer: it accepts any client, accepts
// the config request, answers the client's keepalive pings and counts them,
// and can ping the client itself. It lets tests observe client-side behaviour
// (ping cadence, ping replies) a real server does not expose.
type FakeServer struct {
	Port  int
	pings atomic.Int32
	conns atomic.Int32
	// last is the most recent connection that completed the config handshake.
	last atomic.Pointer[ssh.ServerConn]
}

// Pings is the number of "ping" requests received from clients so far.
func (f *FakeServer) Pings() int { return int(f.pings.Load()) }

// Conns is the number of client connections that completed the config handshake.
func (f *FakeServer) Conns() int { return int(f.conns.Load()) }

// PingClient sends the "ping" global request a chisel server's keepalive sends
// (share/tunnel/tunnel.go keepAlivePing) to the most recently configured
// client, and returns the client's reply.
func (f *FakeServer) PingClient(t testing.TB) (ok bool, payload []byte) {
	t.Helper()
	sc := f.last.Load()
	if sc == nil {
		t.Fatal("no client has completed the config handshake")
	}
	type reply struct {
		ok      bool
		payload []byte
		err     error
	}
	done := make(chan reply, 1)
	go func() {
		ok, payload, err := sc.SendRequest("ping", true, nil)
		done <- reply{ok, payload, err}
	}()
	select {
	case r := <-done:
		if r.err != nil {
			t.Fatalf("ping: %v", r.err)
		}
		return r.ok, r.payload
	case <-time.After(5 * time.Second):
		t.Fatal("the client did not answer the ping")
		return false, nil
	}
}

// Server returns a handle clients can connect through (Via, StartClient).
func (f *FakeServer) Server() *Server { return &Server{Port: f.Port} }

// StartFakeServer listens on a free port until the test ends.
func StartFakeServer(t testing.TB) *FakeServer {
	t.Helper()
	_, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	signer, err := ssh.NewSignerFromKey(priv)
	if err != nil {
		t.Fatal(err)
	}
	// Accept "none" and any password: real chisel clients only offer password auth.
	cfg := &ssh.ServerConfig{
		NoClientAuth:     true,
		PasswordCallback: func(ssh.ConnMetadata, []byte) (*ssh.Permissions, error) { return nil, nil },
		ServerVersion:    "SSH-chisel-v3-server",
	}
	cfg.AddHostKey(signer)
	f := &FakeServer{Port: FreePort(t)}
	ln, err := net.Listen("tcp", fmt.Sprintf("127.0.0.1:%d", f.Port))
	if err != nil {
		t.Fatal(err)
	}
	up := websocket.Upgrader{Subprotocols: []string{Subprotocol}}
	srv := &http.Server{Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		ws, err := up.Upgrade(w, r, nil)
		if err != nil {
			return
		}
		go f.serve(&wsConn{ws: ws}, cfg)
	})}
	go srv.Serve(ln)
	t.Cleanup(func() { srv.Close() })
	return f
}

func (f *FakeServer) serve(c net.Conn, cfg *ssh.ServerConfig) {
	sc, chans, reqs, err := ssh.NewServerConn(c, cfg)
	if err != nil {
		c.Close()
		return
	}
	defer sc.Close()
	go func() {
		for ch := range chans {
			ch.Reject(ssh.Prohibited, "")
		}
	}()
	for r := range reqs {
		switch r.Type {
		case "config":
			f.last.Store(sc)
			f.conns.Add(1)
			r.Reply(true, nil)
		case "ping":
			f.pings.Add(1)
			r.Reply(true, []byte("pong"))
		default:
			r.Reply(false, nil)
		}
	}
}

// OpenChannel opens a "chisel" channel to dst on the most recently configured
// client, as a server does for a reverse remote
// (share/tunnel/tunnel_in_proxy.go), and returns the open error: nil if the
// client accepted (the channel is then closed), an *ssh.OpenChannelError if
// it refused.
func (f *FakeServer) OpenChannel(t testing.TB, dst string) error {
	t.Helper()
	sc := f.last.Load()
	if sc == nil {
		t.Fatal("no client has completed the config handshake")
	}
	done := make(chan error, 1)
	go func() {
		ch, reqs, err := sc.OpenChannel("chisel", []byte(dst))
		if err == nil {
			go ssh.DiscardRequests(reqs)
			ch.Close()
		}
		done <- err
	}()
	select {
	case err := <-done:
		return err
	case <-time.After(5 * time.Second):
		t.Fatal("the client did not answer the channel open")
		return nil
	}
}
