package conformance_test

import (
	"bytes"
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	"github.com/jpillora/chisel/conformance/harness"
)

// Ports of test/e2e/ws_limit_test.go plus CHISEL_WS_READ_LIMIT.

func dialRawWS(t *testing.T, port int) *websocket.Conn {
	t.Helper()
	ws, _, err := (&websocket.Dialer{
		HandshakeTimeout: 5 * time.Second,
		Subprotocols:     []string{"chisel-v3"},
	}).Dial(fmt.Sprintf("ws://127.0.0.1:%d", port), http.Header{})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { ws.Close() })
	// Drain the SSH identification so a later read cannot consume the banner
	// and falsely look like the connection survived.
	ws.SetReadDeadline(time.Now().Add(5 * time.Second))
	typ, id, err := ws.ReadMessage()
	if err != nil {
		t.Fatalf("read SSH identification: %v", err)
	}
	if typ != websocket.BinaryMessage || !bytes.HasPrefix(id, []byte("SSH-")) {
		t.Fatalf("unexpected identification: type=%d %q", typ, id)
	}
	return ws
}

// assertWSDropsMessage sends a binary message of size bytes and requires the
// server to close or reset the connection rather than buffer it.
func assertWSDropsMessage(t *testing.T, ws *websocket.Conn, size int) {
	t.Helper()
	ws.SetWriteDeadline(time.Now().Add(5 * time.Second))
	if err := ws.WriteMessage(websocket.BinaryMessage, bytes.Repeat([]byte("A"), size)); err != nil {
		if ne, ok := err.(net.Error); ok && ne.Timeout() {
			t.Fatalf("timed out sending %d byte message: %v", size, err)
		}
		return // close/reset while writing: limit enforced
	}
	ws.SetReadDeadline(time.Now().Add(5 * time.Second))
	if _, _, err := ws.ReadMessage(); err == nil {
		t.Fatalf("received a message after a %d byte message", size)
	} else if ne, ok := err.(net.Error); ok && ne.Timeout() {
		t.Fatalf("connection still alive 5s after a %d byte message", size)
	}
}

// An unauthenticated peer sending a message above the default 512 KiB limit
// is disconnected. Original: TestPreAuthOversizedMessage.
//
// conformance:tags viable
func TestWSDefaultReadLimitDropsOversizedPreAuthMessage(t *testing.T) {
	srv := harness.StartServer(t)
	assertWSDropsMessage(t, dialRawWS(t, srv.Port), 512*1024+1)
}

// CHISEL_WS_READ_LIMIT lowers the limit.
//
// conformance:tags viable
func TestWSReadLimitEnvLowersLimit(t *testing.T) {
	srv := harness.StartServerEnv(t, []string{"CHISEL_WS_READ_LIMIT=32768"})
	assertWSDropsMessage(t, dialRawWS(t, srv.Port), 40*1024)
}

// A real SSH config request above the former 64 KiB cap traverses the
// default envelope. Original: TestLargeConfigMessage.
//
// conformance:tags viable
func TestWSLargeConfigMessageAccepted(t *testing.T) {
	srv := harness.StartServer(t)
	sc := harness.DialSSH(t, srv.Port, "", "")
	cfg, err := json.Marshal(map[string]any{
		// the development prefix suppresses the version-mismatch logging
		"Version": "0.0.0-" + strings.Repeat("x", 96*1024),
	})
	if err != nil {
		t.Fatal(err)
	}
	ok, reply, err := sc.SendRequest("config", true, cfg)
	if err != nil {
		t.Fatalf("send large config request: %v", err)
	}
	if !ok {
		t.Fatalf("large config rejected: %s", reply)
	}
}
