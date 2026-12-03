package outcome_test

import (
	"os"
	"path/filepath"
	"slices"
	"testing"

	"github.com/jpillora/chisel/conformance/outcome"
)

// sample covers every shape the conformance tools meet in `go test -json`
// output: passes, failures with and without test-authored output, subtests
// (which count towards their parent), skips, package-level events, non-JSON
// noise, and a test that started but never finished (the suite timed out or
// the test binary exited: go test emits only a package-level "fail").
const sample = `{"Action":"start","Package":"p"}
{"Action":"run","Test":"TestA"}
{"Action":"output","Test":"TestA","Output":"=== RUN   TestA\n"}
{"Action":"output","Test":"TestA","Output":"    a_test.go:12: connect refused\n"}
{"Action":"output","Test":"TestA","Output":"    a_test.go:13: second line\n"}
{"Action":"output","Test":"TestA","Output":"--- FAIL: TestA (0.10s)\n"}
{"Action":"fail","Test":"TestA"}
{"Action":"run","Test":"TestB"}
{"Action":"run","Test":"TestB/sub"}
{"Action":"pass","Test":"TestB/sub"}
{"Action":"pass","Test":"TestB"}
{"Action":"run","Test":"TestC"}
{"Action":"output","Test":"TestC/sub","Output":"    c_test.go:1: sub failed\n"}
{"Action":"fail","Test":"TestC/sub"}
{"Action":"fail","Test":"TestC"}
{"Action":"run","Test":"TestD"}
{"Action":"skip","Test":"TestD"}
garbage
{"Action":"run","Test":"TestHang"}
{"Action":"run","Test":"TestHang/sub"}
{"Action":"output","Test":"TestHang/sub","Output":"    h_test.go:7: waiting\n"}
{"Action":"run","Test":"TestQuiet"}
{"Action":"output","Package":"p","Output":"panic: test timed out after 10m0s\n"}
{"Action":"fail","Package":"p"}
`

func TestParseClassifiesTopLevelTests(t *testing.T) {
	got := outcome.Parse([]byte(sample))
	want := []outcome.Test{
		{Name: "TestA", Status: outcome.Fail, Error: "a_test.go:12: connect refused"},
		{Name: "TestB", Status: outcome.Pass},
		{Name: "TestC", Status: outcome.Fail, Error: "c_test.go:1: sub failed"},
		{Name: "TestD", Status: outcome.Skip},
		{Name: "TestHang", Status: outcome.Unfinished, Error: "h_test.go:7: waiting"},
		{Name: "TestQuiet", Status: outcome.Unfinished},
	}
	if !slices.Equal(got, want) {
		t.Fatalf("got  %+v\nwant %+v", got, want)
	}
}

func TestPassedIsSortedUniqueTopLevelPasses(t *testing.T) {
	tests := outcome.Parse([]byte(`{"Action":"pass","Test":"TestZ"}
{"Action":"pass","Test":"TestA/sub"}
{"Action":"pass","Test":"TestA"}
{"Action":"pass","Test":"TestZ"}
{"Action":"pass","Package":"p"}
`))
	if got, want := outcome.Passed(tests), []string{"TestA", "TestZ"}; !slices.Equal(got, want) {
		t.Fatalf("got %v, want %v", got, want)
	}
}

// A test that never finished did not pass, and it did fail: the ratchet and
// the summary must agree on that.
func TestFailedIncludesUnfinishedInOrder(t *testing.T) {
	var got []string
	for _, f := range outcome.Failed(outcome.Parse([]byte(sample))) {
		got = append(got, f.Name)
	}
	if want := []string{"TestA", "TestC", "TestHang", "TestQuiet"}; !slices.Equal(got, want) {
		t.Fatalf("got %v, want %v", got, want)
	}
	if slices.Contains(outcome.Passed(outcome.Parse([]byte(sample))), "TestHang") {
		t.Fatal("an unfinished test must not count as passed")
	}
}

func TestReadResults(t *testing.T) {
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "go-go.json"), []byte(`{"Action":"pass","Test":"TestA"}`+"\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	tests, ok, err := outcome.ReadResults(dir, "go-go")
	if err != nil || !ok || !slices.Equal(outcome.Passed(tests), []string{"TestA"}) {
		t.Fatalf("present: tests=%+v ok=%v err=%v", tests, ok, err)
	}
	// A missing file means the combo did not run (e.g. no binary): no error.
	tests, ok, err = outcome.ReadResults(dir, "rust-go")
	if err != nil || ok || len(tests) != 0 {
		t.Fatalf("missing: tests=%+v ok=%v err=%v", tests, ok, err)
	}
	// Anything else unreadable is an error.
	if err := os.Mkdir(filepath.Join(dir, "go-rust.json"), 0o755); err != nil {
		t.Fatal(err)
	}
	if _, _, err := outcome.ReadResults(dir, "go-rust"); err == nil {
		t.Fatal("want an error for an unreadable results file")
	}
}
