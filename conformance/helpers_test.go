package conformance_test

import (
	"errors"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// bins returns the server and client binaries under test, labelled, so
// root-level behaviour (help, version, usage errors) is checked on both.
func bins(t *testing.T) map[string]string {
	t.Helper()
	return map[string]string{"server-bin": harness.ServerBin(t), "client-bin": harness.ClientBin(t)}
}

// binFor returns the binary under test for a chisel command.
func binFor(t testing.TB, cmd string) string {
	t.Helper()
	if cmd == "client" {
		return harness.ClientBin(t)
	}
	return harness.ServerBin(t)
}

func run(t *testing.T, bin string, args ...string) harness.Result {
	t.Helper()
	return harness.Run(t, harness.Cmd{Bin: bin, Args: args}, 10*time.Second)
}

func assertContains(t *testing.T, what, s string, subs ...string) {
	t.Helper()
	for _, sub := range subs {
		if !strings.Contains(s, sub) {
			t.Errorf("%s missing %q:\n%s", what, sub, s)
		}
	}
}

// assertExitCode waits for p to exit and fails unless its exit code is want,
// dumping its logs.
func assertExitCode(t *testing.T, p *harness.Proc, want int) {
	t.Helper()
	if code := p.WaitExit(t, 10*time.Second); code != want {
		t.Fatalf("exit %d, want %d:\n%s", code, want, p.Logs())
	}
}

// serverProc spawns `chisel server args...` with env and returns it without waiting.
func serverProc(t *testing.T, env []string, args ...string) *harness.Proc {
	t.Helper()
	return harness.Spawn(t, harness.Cmd{Bin: harness.ServerBin(t), Args: append([]string{"server"}, args...), Env: env})
}

func fingerprintOf(t *testing.T, p *harness.Proc) string {
	t.Helper()
	return (&harness.Server{Proc: p}).Fingerprint(t)
}

// listeningServer spawns `chisel server --port <free> args...` and waits until it listens.
func listeningServer(t *testing.T, env []string, args ...string) *harness.Proc {
	t.Helper()
	return harness.StartServerEnv(t, env, args...).Proc
}

// assertPidFile checks dir/chisel.pid holds pid in decimal with no newline, mode 0644.
func assertPidFile(t *testing.T, dir string, pid int) {
	t.Helper()
	path := filepath.Join(dir, "chisel.pid")
	b, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("no pid file: %v", err)
	}
	if string(b) != strconv.Itoa(pid) {
		t.Fatalf("pid file %q, want %d (decimal, no newline)", b, pid)
	}
	if st, _ := os.Stat(path); st.Mode().Perm() != 0o644 {
		t.Fatalf("pid file mode %v, want 0644", st.Mode().Perm())
	}
}

// idleRemote is a local-forward remote on a free port to a closed port, for
// tests that only need a client to hold a tunnel open.
func idleRemote(t *testing.T) string {
	t.Helper()
	return fmt.Sprintf("127.0.0.1:%d:127.0.0.1:1", harness.FreePort(t))
}

// freeRemote returns a remote spec "<free local port>:<target>" so tests never
// bind a fixed local port (combos run concurrently).
func freeRemote(t *testing.T, target string) string {
	t.Helper()
	return fmt.Sprintf("%d:%s", harness.FreePort(t), target)
}

// refusedDial is Go's own error text for dialling 127.0.0.1:port with nothing
// listening there, as the exit side's net.Dialer reports it in a channel reject
// or a --backend proxy error. The wording is the platform's: "connect:
// connection refused" on POSIX, "connectex: No connection could be made ..." on
// Windows, so a test that pins the refusal must ask Go rather than hard-code it.
func refusedDial(t *testing.T, port int) string {
	t.Helper()
	conn, err := net.Dial("tcp", fmt.Sprintf("127.0.0.1:%d", port))
	if err == nil {
		conn.Close()
		t.Fatalf("127.0.0.1:%d accepted a connection; want it refused", port)
	}
	return err.Error()
}

// resetRead is Go's own text for a read that fails because the peer reset the
// connection, after the "read tcp <local>-><remote>: " that names the ends:
// "read: connection reset by peer" on POSIX, "wsarecv: An existing connection
// was forcibly closed ..." on Windows.
func resetRead(t *testing.T) string {
	t.Helper()
	addr := harness.StartTCP(t, func(c net.Conn) {
		c.Read(make([]byte, 1))
		harness.Reset(c)
	})
	conn, err := net.Dial("tcp", addr)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if _, err := conn.Write([]byte("x")); err != nil {
		t.Fatal(err)
	}
	_, err = conn.Read(make([]byte, 1))
	var op *net.OpError
	if !errors.As(err, &op) {
		t.Fatalf("read after a reset: got %v, want a *net.OpError", err)
	}
	return op.Err.Error()
}
