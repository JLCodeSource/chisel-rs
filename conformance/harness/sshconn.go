package harness

import (
	"encoding/json"
	"fmt"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	"golang.org/x/crypto/ssh"
)

// SSHConn is a hand-rolled chisel peer: a websocket carrying an SSH session,
// used to misbehave in ways the real client never does.
type SSHConn struct{ ssh.Conn }

// DialSSH opens a chisel websocket to 127.0.0.1:port and completes the SSH
// handshake with the given credentials. It does not send the config request.
func DialSSH(t testing.TB, port int, user, pass string) *SSHConn {
	t.Helper()
	ws, _, err := (&websocket.Dialer{
		HandshakeTimeout: 5 * time.Second,
		Subprotocols:     []string{"chisel-v3"},
	}).Dial(fmt.Sprintf("ws://127.0.0.1:%d", port), http.Header{})
	if err != nil {
		t.Fatalf("websocket dial: %v", err)
	}
	sc, chans, reqs, err := ssh.NewClientConn(&wsConn{ws: ws}, "", &ssh.ClientConfig{
		User:            user,
		Auth:            []ssh.AuthMethod{ssh.Password(pass)},
		HostKeyCallback: ssh.InsecureIgnoreHostKey(),
	})
	if err != nil {
		t.Fatalf("ssh handshake: %v", err)
	}
	go ssh.DiscardRequests(reqs)
	go func() {
		for c := range chans {
			c.Reject(ssh.Prohibited, "")
		}
	}()
	return &SSHConn{sc}
}

// SendConfig sends the chisel "config" request for the given remote strings
// (e.g. "0.0.0.0:8000:127.0.0.1:80", "R:..." for reverse) and fails unless
// the server accepts it.
func (c *SSHConn) SendConfig(t testing.TB, remotes ...string) {
	t.Helper()
	if ok, reply := c.TrySendConfig(t, remotes...); !ok {
		t.Fatalf("config rejected: %s", reply)
	}
}

// TrySendConfig is SendConfig without the acceptance check: it reports
// whether the server accepted the config, and its reply.
func (c *SSHConn) TrySendConfig(t testing.TB, remotes ...string) (bool, string) {
	t.Helper()
	var rs []map[string]any
	for _, r := range remotes {
		rs = append(rs, parseRemote(t, r))
	}
	cfg, err := json.Marshal(map[string]any{"Version": "0", "Remotes": rs})
	if err != nil {
		t.Fatal(err)
	}
	ok, reply, err := c.SendRequest("config", true, cfg)
	if err != nil {
		t.Fatalf("config request: %v", err)
	}
	return ok, string(reply)
}

// parseRemote handles the simple forms used by tests:
// [R:]lhost:lport:rhost:rport, all TCP, and lport:socks.
func parseRemote(t testing.TB, s string) map[string]any {
	t.Helper()
	rev := strings.HasPrefix(s, "R:")
	parts := strings.Split(strings.TrimPrefix(s, "R:"), ":")
	if len(parts) == 2 && parts[1] == "socks" {
		return map[string]any{
			"LocalHost": "127.0.0.1", "LocalPort": parts[0], "LocalProto": "tcp",
			"RemoteHost": "", "RemotePort": "", "RemoteProto": "tcp",
			"Socks": true, "UDPSocks": false, "Reverse": rev, "Stdio": false,
		}
	}
	if len(parts) != 4 {
		t.Fatalf("parseRemote supports lhost:lport:rhost:rport only, got %q", s)
	}
	return map[string]any{
		"LocalHost": parts[0], "LocalPort": parts[1], "LocalProto": "tcp",
		"RemoteHost": parts[2], "RemotePort": parts[3], "RemoteProto": "tcp",
		"Socks": false, "UDPSocks": false, "Reverse": rev, "Stdio": false,
	}
}
