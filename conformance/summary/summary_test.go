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
