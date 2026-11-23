package harness

import (
	"fmt"
	"io"
	"net/http"
	"strings"
	"testing"
	"time"
)

// Server is a running chisel server plus per-test client options.
type Server struct {
	*Proc
	Port      int
	clientOpt []string
}

// StartServer spawns `chisel server --port <free>` with extra args and waits
// until it is listening.
func StartServer(t testing.TB, args ...string) *Server {
	t.Helper()
	port := FreePort(t)
	a := append([]string{"server", "--port", fmt.Sprint(port)}, args...)
	p := Spawn(t, Cmd{Bin: ServerBin(t), Args: a})
	p.WaitLog(t, "Listening", 10*time.Second)
	return &Server{Proc: p, Port: port}
}

// Via returns a copy of s whose clients get extra flags (e.g. --proxy).
func (s *Server) Via(clientArgs ...string) *Server {
	c := *s
	c.clientOpt = append(append([]string{}, s.clientOpt...), clientArgs...)
	return &c
}

func (s *Server) clientArgs(remotes []string) []string {
	a := []string{"client"}
	a = append(a, s.clientOpt...)
	a = append(a, fmt.Sprintf("127.0.0.1:%d", s.Port))
	return append(a, remotes...)
}

// StartClient spawns a client with the remotes and waits for "Connected".
func StartClient(t testing.TB, s *Server, remotes ...string) *Proc {
	t.Helper()
	p := Spawn(t, Cmd{Bin: ClientBin(t), Args: s.clientArgs(remotes)})
	p.WaitLog(t, "Connected", 10*time.Second)
	return p
}

// AppendServer is an HTTP server that replies with the request body plus "!".
type AppendServer struct {
	Addr string
	Port string
}

// StartAppendServer mirrors the fileserver from the original e2e setup.
func StartAppendServer(t testing.TB) AppendServer {
	t.Helper()
	addr := StartHTTP(t, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		b, _ := io.ReadAll(r.Body)
		w.Write(append(b, '!'))
	}))
	return AppendServer{Addr: addr, Port: addr[strings.LastIndex(addr, ":")+1:]}
}

// Post sends body to url and returns the response body.
func Post(t testing.TB, url, body string) string {
	t.Helper()
	cl := &http.Client{Timeout: 10 * time.Second}
	resp, err := cl.Post(url, "text/plain", strings.NewReader(body))
	if err != nil {
		t.Fatalf("post %s: %v", url, err)
	}
	defer resp.Body.Close()
	b, err := io.ReadAll(resp.Body)
	if err != nil {
		t.Fatalf("read response: %v", err)
	}
	return string(b)
}
