package harness

import (
	"fmt"
	"net/http"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	"golang.org/x/crypto/ssh"
)

// TryDialSSH is DialSSH for logins that may be refused: it returns the
// handshake error instead of failing the test. The caller closes the result.
func TryDialSSH(t testing.TB, port int, user, pass string) (*SSHConn, error) {
	t.Helper()
	ws, _, err := (&websocket.Dialer{
		HandshakeTimeout: 5 * time.Second,
		Subprotocols:     []string{"chisel-v3"},
	}).Dial(fmt.Sprintf("ws://127.0.0.1:%d", port), http.Header{})
	if err != nil {
		return nil, fmt.Errorf("websocket dial: %w", err)
	}
	sc, chans, reqs, err := ssh.NewClientConn(&wsConn{ws: ws}, "", &ssh.ClientConfig{
		User:            user,
		Auth:            []ssh.AuthMethod{ssh.Password(pass)},
		HostKeyCallback: ssh.InsecureIgnoreHostKey(),
		Timeout:         5 * time.Second,
	})
	if err != nil {
		ws.Close()
		return nil, err
	}
	go ssh.DiscardRequests(reqs)
	go func() {
		for c := range chans {
			c.Reject(ssh.Prohibited, "")
		}
	}()
	return &SSHConn{Conn: sc}, nil
}
