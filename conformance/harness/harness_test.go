package harness_test

import (
	"io"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// conformance:tags mvp
func TestFreePortIsUsable(t *testing.T) {
	p := harness.FreePort(t)
	if p <= 0 {
		t.Fatalf("bad port %d", p)
	}
	l, err := net.Listen("tcp", net.JoinHostPort("127.0.0.1", itoa(p)))
	if err != nil {
		t.Fatalf("port %d not usable: %v", p, err)
	}
	l.Close()
}

// conformance:tags mvp
func TestSpawnReadinessLogsAndStop(t *testing.T) {
	p := harness.Spawn(t, harness.Cmd{
		Bin:  "sh",
		Args: []string{"-c", `echo "hello $FOO"; sleep 60`},
		Env:  []string{"FOO=bar"},
	})
	p.WaitLog(t, "hello bar", 5*time.Second)
	if !strings.Contains(p.Logs(), "hello bar") {
		t.Fatalf("logs missing output: %q", p.Logs())
	}
	if p.Exited() {
		t.Fatal("process should still be running")
	}
	p.Stop()
	if !p.Exited() {
		t.Fatal("process should be dead after Stop")
	}
}

// conformance:tags mvp
func TestWaitPort(t *testing.T) {
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer l.Close()
	harness.WaitPort(t, l.Addr().String(), 2*time.Second)
}

// conformance:tags mvp
func TestWaitPortTimeoutReported(t *testing.T) {
	err := harness.TryWaitPort("127.0.0.1:"+itoa(harness.FreePort(t)), 200*time.Millisecond)
	if err == nil {
		t.Fatal("expected timeout error for closed port")
	}
}

// conformance:tags mvp
func TestEchoAndRoundTrip(t *testing.T) {
	addr := harness.StartEcho(t)
	harness.AssertRoundTrip(t, addr)
}

// conformance:tags mvp
func TestHTTPServer(t *testing.T) {
	addr := harness.StartHTTP(t, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, "pong")
	}))
	resp, err := http.Get("http://" + addr + "/")
	if err != nil {
		t.Fatal(err)
	}
	defer resp.Body.Close()
	b, _ := io.ReadAll(resp.Body)
	if string(b) != "pong" {
		t.Fatalf("got %q", b)
	}
}

// conformance:tags mvp
func TestBinEnvOverride(t *testing.T) {
	fake := filepath.Join(t.TempDir(), "fake-chisel")
	if err := os.WriteFile(fake, []byte("#!/bin/sh\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("CHISEL_SERVER_BIN", fake)
	t.Setenv("CHISEL_CLIENT_BIN", fake)
	if got := harness.ServerBin(t); got != fake {
		t.Fatalf("ServerBin=%q", got)
	}
	if got := harness.ClientBin(t); got != fake {
		t.Fatalf("ClientBin=%q", got)
	}
}

// conformance:tags mvp
func TestParseTags(t *testing.T) {
	src := `package x

// conformance:tags mvp viable
func TestA(t *testing.T) {}

func TestUntagged(t *testing.T) {}

// some doc
// conformance:tags parity
func TestB(t *testing.T) {}
`
	got, err := harness.ParseTags([]byte(src))
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 2 || strings.Join(got["TestA"], ",") != "mvp,viable" || strings.Join(got["TestB"], ",") != "parity" {
		t.Fatalf("unexpected tags: %v", got)
	}
	if _, err := harness.ParseTags([]byte("package x\n// conformance:tags bogus\nfunc TestC(t *testing.T){}\n")); err == nil {
		t.Fatal("expected error for unknown tag")
	}
}

func itoa(i int) string { return strconv.Itoa(i) }

// conformance:tags mvp
func TestFreePortHonoursPortRangeAndNeverRepeats(t *testing.T) {
	t.Setenv("CHISEL_PORT_RANGE", "41000-41999")
	seen := map[int]bool{}
	for i := 0; i < 50; i++ {
		p := harness.FreePort(t)
		if p < 41000 || p > 41999 {
			t.Fatalf("port %d outside CHISEL_PORT_RANGE", p)
		}
		if seen[p] {
			t.Fatalf("port %d handed out twice", p)
		}
		seen[p] = true
	}
}

// conformance:tags mvp
func TestRunSeparatesStdoutStderrAndExitCode(t *testing.T) {
	r := harness.Run(t, harness.Cmd{
		Bin:  "sh",
		Args: []string{"-c", `echo out-$FOO; echo err >&2; exit 3`},
		Env:  []string{"FOO=x"},
	}, 5*time.Second)
	if r.Stdout != "out-x\n" || r.Stderr != "err\n" || r.Code != 3 {
		t.Fatalf("got %+v", r)
	}
}

// conformance:tags mvp
func TestGetReadsStatusHeaderAndBody(t *testing.T) {
	addr := harness.StartHTTP(t, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("X-Seen", r.Header.Get("X-Send"))
		w.WriteHeader(http.StatusTeapot)
		w.Write([]byte("short and stout"))
	}))
	req, _ := http.NewRequest(http.MethodGet, "http://"+addr+"/", nil)
	req.Header.Set("X-Send", "yes")
	r := harness.Do(t, req)
	if r.Status != http.StatusTeapot || r.Body != "short and stout" || r.Header.Get("X-Seen") != "yes" {
		t.Fatalf("got %+v", r)
	}
	if got := harness.Get(t, "http://"+addr+"/").Status; got != http.StatusTeapot {
		t.Fatalf("Get status %d", got)
	}
}
