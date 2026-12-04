package harness

import (
	"fmt"
	"io"
	"net/http"
	"regexp"
	"strings"
	"testing"
	"time"
)

// Server is a running chisel server plus per-test client options.
type Server struct {
	*Proc
	Port      int
	clientOpt []string
	base      string // client URL prefix without port; default 127.0.0.1
	env       []string
	args      []string // server args after --port, replayed by Restart
}

// startWait is how long tests wait for a server to log "Listening". A healthy
// server takes well under a second, but on a loaded host (several matrix runs
// and builds at once) process start has stalled past 10s and failed a passing
// test (crs-28u). The wait ends early when the server exits, so a real failure
// still fails fast.
const startWait = 30 * time.Second

// WaitListening fails the test unless the server logs "Listening" within
// startWait.
func (p *Proc) WaitListening(t testing.TB) {
	t.Helper()
	p.WaitLog(t, "Listening", startWait)
}

// StartServer spawns `chisel server --port <free>` with extra args and waits
// until it is listening.
func StartServer(t testing.TB, args ...string) *Server {
	t.Helper()
	return StartServerEnv(t, nil, args...)
}

// StartServerEnv is StartServer with extra KEY=VALUE environment entries.
func StartServerEnv(t testing.TB, env []string, args ...string) *Server {
	t.Helper()
	port := FreePort(t)
	p := spawnServer(t, env, append([]string{"--port", fmt.Sprint(port)}, args...))
	p.WaitListening(t)
	return &Server{Proc: p, Port: port, env: env, args: args}
}

// Restart stops the server and starts a new one on the same port with the
// same arguments (so the same --key and fingerprint), waiting until it is
// listening again.
func (s *Server) Restart(t testing.TB) {
	t.Helper()
	s.Stop()
	// Something can hold the freed port for a moment; a new server that finds it taken exits at
	// once, so start another until one listens (crs-53e).
	for deadline := time.Now().Add(startWait); ; time.Sleep(100 * time.Millisecond) {
		s.Proc = spawnServer(t, s.env, append([]string{"--port", fmt.Sprint(s.Port)}, s.args...))
		if s.Proc.startedListening() || !addrInUse(s.Proc.Logs()) || time.Now().After(deadline) {
			break
		}
	}
	s.Proc.WaitListening(t)
}

// startedListening waits up to startWait for p to log "Listening", and is false if p exits
// first.
func (p *Proc) startedListening() bool {
	for deadline := time.Now().Add(startWait); time.Now().Before(deadline); time.Sleep(25 * time.Millisecond) {
		if strings.Contains(p.Logs(), "Listening") {
			return true
		}
		if p.Exited() {
			return strings.Contains(p.Logs(), "Listening")
		}
	}
	return false
}

// addrInUse reports whether logs show a failed bind of a port in use (Go's and Rust's
// wording on Unix, and Windows' WSAEADDRINUSE text).
func addrInUse(logs string) bool {
	l := strings.ToLower(logs)
	return strings.Contains(l, "address already in use") || strings.Contains(l, "only one usage of each socket address")
}

// SpawnServer spawns `chisel server <args>` without waiting for it to listen,
// for servers expected to exit (invalid flags, bad auth files).
func SpawnServer(t testing.TB, args ...string) *Proc {
	t.Helper()
	return spawnServer(t, nil, args)
}

func spawnServer(t testing.TB, env, args []string) *Proc {
	t.Helper()
	return Spawn(t, Cmd{Bin: ServerBin(t), Args: append([]string{"server"}, args...), Env: env})
}

var fingerprintRe = regexp.MustCompile(`Fingerprint (\S+)`)

// Fingerprint returns the SHA256 fingerprint the server logged at startup.
func (s *Server) Fingerprint(t testing.TB) string {
	t.Helper()
	m := fingerprintRe.FindStringSubmatch(s.Logs())
	if m == nil {
		t.Fatalf("no fingerprint in server logs:\n%s", s.Logs())
	}
	return m[1]
}

// Addr is the host:port clients dial (without any At/Via adjustments).
func (s *Server) Addr() string { return fmt.Sprintf("127.0.0.1:%d", s.Port) }

// Via returns a copy of s whose clients get extra flags (e.g. --proxy).
func (s *Server) Via(clientArgs ...string) *Server {
	c := *s
	c.clientOpt = append(append([]string{}, s.clientOpt...), clientArgs...)
	return &c
}

// Through returns a copy of s whose clients dial port instead of the server's,
// for a proxy in front of it (StartResetProxy, StartFreezableProxy).
func (s *Server) Through(port int) *Server {
	c := *s
	c.Port = port
	return &c
}

// At returns a copy of s whose clients connect to base (e.g.
// "https://localhost") instead of 127.0.0.1; the port is appended.
func (s *Server) At(base string) *Server {
	c := *s
	c.base = base
	return &c
}

func (s *Server) clientArgs(remotes []string) []string {
	base := s.base
	if base == "" {
		base = "127.0.0.1"
	}
	a := []string{"client"}
	a = append(a, s.clientOpt...)
	a = append(a, fmt.Sprintf("%s:%d", base, s.Port))
	return append(a, remotes...)
}

// StartClient spawns a client with the remotes and waits for "Connected".
func StartClient(t testing.TB, s *Server, remotes ...string) *Proc {
	t.Helper()
	return StartClientEnv(t, s, nil, remotes...)
}

// StartClientEnv is StartClient with extra KEY=VALUE environment entries.
func StartClientEnv(t testing.TB, s *Server, env []string, remotes ...string) *Proc {
	t.Helper()
	p := spawnClient(t, s, env, remotes)
	p.WaitLog(t, "Connected", 10*time.Second)
	return p
}

// SpawnClient spawns a client without waiting for "Connected", for clients
// expected to be rejected.
func SpawnClient(t testing.TB, s *Server, remotes ...string) *Proc {
	t.Helper()
	return spawnClient(t, s, nil, remotes)
}

// SpawnClientEnv is SpawnClient with extra KEY=VALUE environment entries.
func SpawnClientEnv(t testing.TB, s *Server, env []string, remotes ...string) *Proc {
	t.Helper()
	return spawnClient(t, s, env, remotes)
}

func spawnClient(t testing.TB, s *Server, env, remotes []string) *Proc {
	t.Helper()
	return Spawn(t, Cmd{Bin: ClientBin(t), Args: s.clientArgs(remotes), Env: env})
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

// AssertAppendPost waits for a tunnel's local end on 127.0.0.1:local and checks
// that a POST of body through it comes back from the append server
// (StartAppendServer) with "!" added: the original e2e tunnel check.
func AssertAppendPost(t testing.TB, local int, body string) {
	t.Helper()
	WaitPort(t, fmt.Sprintf("127.0.0.1:%d", local), PortWait)
	if got, want := Post(t, fmt.Sprintf("http://localhost:%d", local), body), body+"!"; got != want {
		t.Fatalf("POST %q through port %d: got %q, want %q (the append server adds \"!\")", body, local, got, want)
	}
}

// AssertPostTunnel starts an append server, connects a client to s forwarding
// a free local port to it, and checks a POST through the tunnel
// (AssertAppendPost).
func AssertPostTunnel(t testing.TB, s *Server) {
	t.Helper()
	AssertPostTunnelEnv(t, s, nil)
}

// AssertPostTunnelEnv is AssertPostTunnel with extra KEY=VALUE environment
// entries for the client.
func AssertPostTunnelEnv(t testing.TB, s *Server, env []string) {
	t.Helper()
	file := StartAppendServer(t)
	local := FreePort(t)
	StartClientEnv(t, s, env, fmt.Sprintf("%d:127.0.0.1:%s", local, file.Port))
	AssertAppendPost(t, local, "foo")
}

// AssertTunnel starts an echo server, connects a client to s forwarding a
// free local port to it, and checks a payload round-trips through the tunnel.
func AssertTunnel(t testing.TB, s *Server) {
	t.Helper()
	AssertTunnelEnv(t, s, nil)
}

// AssertTunnelEnv is AssertTunnel with extra KEY=VALUE environment entries for the client.
func AssertTunnelEnv(t testing.TB, s *Server, env []string) {
	t.Helper()
	echo := StartEcho(t)
	local := FreePort(t)
	StartClientEnv(t, s, env, fmt.Sprintf("127.0.0.1:%d:%s", local, echo))
	addr := fmt.Sprintf("127.0.0.1:%d", local)
	WaitPort(t, addr, PortWait)
	AssertRoundTrip(t, addr)
}
