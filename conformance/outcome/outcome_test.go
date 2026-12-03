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

// twoRuns is `go test -json -count=2` output: every test runs twice in one
// process. TestFlap passes in run 1 and fails in run 2; TestHang passes in
// run 1 and is still running when run 2 times out.
const twoRuns = `{"Action":"run","Test":"TestStable"}
{"Action":"pass","Test":"TestStable"}
{"Action":"run","Test":"TestFlap"}
{"Action":"pass","Test":"TestFlap"}
{"Action":"run","Test":"TestHang"}
{"Action":"pass","Test":"TestHang"}
{"Action":"run","Test":"TestSkip"}
{"Action":"skip","Test":"TestSkip"}
{"Action":"run","Test":"TestStable"}
{"Action":"pass","Test":"TestStable"}
{"Action":"run","Test":"TestFlap"}
{"Action":"output","Test":"TestFlap","Output":"    f_test.go:3: lost the race\n"}
{"Action":"fail","Test":"TestFlap"}
{"Action":"run","Test":"TestSkip"}
{"Action":"skip","Test":"TestSkip"}
{"Action":"run","Test":"TestHang"}
{"Action":"fail","Package":"p"}
`

// A test that passed once and failed once did not pass: one run hiding the
// other is exactly what lets a flake into (or out of) the expectations.
func TestPassedRequiresEveryRunToPass(t *testing.T) {
	if got, want := outcome.Passed(outcome.Parse([]byte(twoRuns))), []string{"TestStable"}; !slices.Equal(got, want) {
		t.Fatalf("got %v, want %v", got, want)
	}
}

func TestFlakyReportsTestsWhoseOutcomeDiffersBetweenRuns(t *testing.T) {
	if got, want := outcome.Flaky(outcome.Parse([]byte(twoRuns))), []string{"TestFlap", "TestHang"}; !slices.Equal(got, want) {
		t.Fatalf("got %v, want %v", got, want)
	}
	if got := outcome.Flaky(outcome.Parse([]byte(sample))); len(got) != 0 {
		t.Fatalf("a single run cannot flap, got %v", got)
	}
}

// Runs counts how many times each top-level test ran, finished or not.
func TestRunsCountsEveryRunOfEachTest(t *testing.T) {
	got := outcome.Runs(outcome.Parse([]byte(twoRuns)))
	want := map[string]int{"TestStable": 2, "TestFlap": 2, "TestHang": 2, "TestSkip": 2}
	if len(got) != len(want) {
		t.Fatalf("got %v, want %v", got, want)
	}
	for k, v := range want {
		if got[k] != v {
			t.Fatalf("got %v, want %v", got, want)
		}
	}
}
