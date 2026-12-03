package summary_test

import (
	"bytes"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/jpillora/chisel/conformance/summary"
)

const sample = `{"Action":"run","Test":"TestA"}
{"Action":"output","Test":"TestA","Output":"=== RUN   TestA\n"}
{"Action":"output","Test":"TestA","Output":"    a_test.go:12: connect refused\n"}
{"Action":"output","Test":"TestA","Output":"    a_test.go:13: second line\n"}
{"Action":"output","Test":"TestA","Output":"--- FAIL: TestA (0.10s)\n"}
{"Action":"fail","Test":"TestA"}
{"Action":"output","Test":"TestB","Output":"--- FAIL: TestB (0.00s)\n"}
{"Action":"fail","Test":"TestB"}
{"Action":"output","Test":"TestC/sub","Output":"    c_test.go:1: sub failed\n"}
{"Action":"fail","Test":"TestC/sub"}
{"Action":"fail","Test":"TestC"}
{"Action":"pass","Test":"TestD"}
garbage
`

func TestFailuresListsTopLevelWithFirstErrorLine(t *testing.T) {
	got := summary.Failures([]byte(sample))
	want := []summary.Failure{
		{Test: "TestA", Error: "a_test.go:12: connect refused"},
		{Test: "TestB", Error: "(no output)"},
		{Test: "TestC", Error: "c_test.go:1: sub failed"},
	}
	if len(got) != len(want) {
		t.Fatalf("got %+v", got)
	}
	for i := range want {
		if got[i] != want[i] {
			t.Fatalf("[%d] got %+v want %+v", i, got[i], want[i])
		}
	}
}

// When the suite times out (or a test exits the binary), go test emits only a
// package-level "fail": the hung test has a "run" event and nothing else. The
// ratchet already counts it as not passed; the summary must name it too, since
// it is the test to look at.
func TestFailuresIncludesTestsThatNeverFinished(t *testing.T) {
	got := summary.Failures([]byte(`{"Action":"run","Test":"TestOK"}
{"Action":"pass","Test":"TestOK"}
{"Action":"run","Test":"TestHang"}
{"Action":"output","Test":"TestHang","Output":"    h_test.go:7: waiting\n"}
{"Action":"output","Package":"p","Output":"panic: test timed out after 10m0s\n"}
{"Action":"fail","Package":"p"}
`))
	want := []summary.Failure{{Test: "TestHang", Error: "did not finish (timed out or exited): h_test.go:7: waiting"}}
	if len(got) != 1 || got[0] != want[0] {
		t.Fatalf("got %+v, want %+v", got, want)
	}
}

func write(t *testing.T, dir, name, body string) {
	t.Helper()
	if err := os.WriteFile(filepath.Join(dir, name), []byte(body), 0o644); err != nil {
		t.Fatal(err)
	}
}

func TestRenderShowsFailuresAndRatchetFindings(t *testing.T) {
	res, exp := t.TempDir(), t.TempDir()
	write(t, res, "go-go.json", sample)
	write(t, exp, "go-go.txt", "TestD\nTestMissing\n")
	write(t, exp, "rust-go.txt", "")
	var buf bytes.Buffer
	if err := summary.Render(&buf, exp, res, []string{"go-go", "rust-go"}); err != nil {
		t.Fatal(err)
	}
	out := buf.String()
	for _, want := range []string{
		"go-go", "TestA", "a_test.go:12: connect refused",
		"REGRESSION TestMissing", "rust-go", "no results",
	} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q in:\n%s", want, out)
		}
	}
}

func TestRenderFlagsUnexpectedPass(t *testing.T) {
	res, exp := t.TempDir(), t.TempDir()
	write(t, res, "go-go.json", `{"Action":"pass","Test":"TestNew"}`+"\n")
	write(t, exp, "go-go.txt", "")
	var buf bytes.Buffer
	if err := summary.Render(&buf, exp, res, []string{"go-go"}); err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(buf.String(), "UNEXPECTED PASS TestNew") {
		t.Fatalf("got:\n%s", buf.String())
	}
}
