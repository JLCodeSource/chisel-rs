package harness

import (
	"fmt"
	"net/http"
	"runtime"
	"strconv"
	"strings"
	"testing"
)

// fatalRecorder is a testing.TB whose Fatal/Fatalf record the message and end
// the calling goroutine, as the real ones do, so a helper's failure path can
// be checked.
type fatalRecorder struct {
	testing.TB
	msg string
}

func (r *fatalRecorder) Helper() {}
func (r *fatalRecorder) Fatalf(format string, args ...any) {
	r.msg = fmt.Sprintf(format, args...)
	runtime.Goexit()
}
func (r *fatalRecorder) Fatal(args ...any) {
	r.msg = fmt.Sprint(args...)
	runtime.Goexit()
}

// failure runs f against a fatalRecorder and returns what it failed with ("" if
// it passed).
func failure(t *testing.T, f func(testing.TB)) string {
	r := &fatalRecorder{TB: t}
	done := make(chan struct{})
	go func() {
		defer close(done)
		f(r)
	}()
	<-done
	return r.msg
}

func port(t *testing.T, addr string) int {
	t.Helper()
	p, err := strconv.Atoi(addr[strings.LastIndex(addr, ":")+1:])
	if err != nil {
		t.Fatal(err)
	}
	return p
}

// AssertAppendPost passes when a POST through the local port comes back from
// the append server with "!" added: here the "tunnel" is the server itself.
func TestAssertAppendPostPasses(t *testing.T) {
	file := StartAppendServer(t)
	if msg := failure(t, func(tb testing.TB) { AssertAppendPost(tb, port(t, file.Addr), "foo") }); msg != "" {
		t.Fatalf("failed: %s", msg)
	}
}

// It fails, naming what came back, when the reply is not the body plus "!".
func TestAssertAppendPostFailsOnAWrongReply(t *testing.T) {
	addr := StartHTTP(t, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { w.Write([]byte("nope")) }))
	msg := failure(t, func(tb testing.TB) { AssertAppendPost(tb, port(t, addr), "foo") })
	if !strings.Contains(msg, `"nope"`) || !strings.Contains(msg, `"foo!"`) {
		t.Fatalf("failure message %q should name the reply and what was wanted", msg)
	}
}
