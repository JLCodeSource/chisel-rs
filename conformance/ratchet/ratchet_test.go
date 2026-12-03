package ratchet_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/jpillora/chisel/conformance/ratchet"
)

func TestParseExpectationsSkipsCommentsAndBlanks(t *testing.T) {
	got := ratchet.ParseExpectations([]byte("# header\nTestA\n\n  TestB  # trailing\r\nTestA\n"))
	if want := []string{"TestA", "TestB"}; !slices.Equal(got, want) {
		t.Fatalf("got %v, want %v", got, want)
	}
}

const sample = `{"Action":"run","Test":"TestA"}
{"Action":"pass","Test":"TestA/sub"}
{"Action":"pass","Test":"TestA"}
{"Action":"run","Test":"TestB"}
{"Action":"fail","Test":"TestB"}
{"Action":"skip","Test":"TestC"}
{"Action":"pass","Test":"TestD"}
not json at all
{"Action":"pass","Package":"p"}
`

func TestPassedIsTopLevelPassesOnly(t *testing.T) {
	got := ratchet.Passed([]byte(sample))
	if want := []string{"TestA", "TestD"}; !slices.Equal(got, want) {
		t.Fatalf("got %v, want %v", got, want)
	}
}

func TestCheckRegression(t *testing.T) {
	r := ratchet.Check([]string{"TestA", "TestB"}, []string{"TestA"})
	if r.OK() || !slices.Equal(r.Regressions, []string{"TestB"}) || len(r.Unexpected) != 0 {
		t.Fatalf("got %+v", r)
	}
}

func TestCheckUnexpectedPass(t *testing.T) {
	r := ratchet.Check([]string{"TestA"}, []string{"TestA", "TestZ"})
	if r.OK() || !slices.Equal(r.Unexpected, []string{"TestZ"}) || len(r.Regressions) != 0 {
		t.Fatalf("got %+v", r)
	}
}

func TestCheckExactMatchAndEmptyAreOK(t *testing.T) {
	if r := ratchet.Check([]string{"TestA"}, []string{"TestA"}); !r.OK() {
		t.Fatalf("exact: %+v", r)
	}
	if r := ratchet.Check(nil, nil); !r.OK() {
		t.Fatalf("empty: %+v", r)
	}
}

func write(t *testing.T, dir, name, body string) {
	t.Helper()
	if err := os.WriteFile(filepath.Join(dir, name), []byte(body), 0o644); err != nil {
		t.Fatal(err)
	}
}

func TestCheckDirPerCombo(t *testing.T) {
	exp, res := t.TempDir(), t.TempDir()
	combos := []string{"go-go", "rust-go", "go-rust", "rust-rust"}
	write(t, exp, "go-go.txt", "TestA\n")
	write(t, res, "go-go.json", `{"Action":"pass","Test":"TestA"}`+"\n")
	// rust combos: nothing expected, and no results file at all (binary missing).
	for _, c := range combos[1:] {
		write(t, exp, c+".txt", "# nothing yet\n")
	}
	reports, err := ratchet.CheckDir(exp, res, combos)
	if err != nil {
		t.Fatal(err)
	}
	for _, c := range combos {
		if !reports[c].OK() {
			t.Errorf("%s: %+v", c, reports[c])
		}
	}
}

func TestCheckDirMissingResultsIsRegressionWhenSomethingExpected(t *testing.T) {
	exp, res := t.TempDir(), t.TempDir()
	write(t, exp, "rust-go.txt", "TestA\n")
	reports, err := ratchet.CheckDir(exp, res, []string{"rust-go"})
	if err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(reports["rust-go"].Regressions, []string{"TestA"}) {
		t.Fatalf("%+v", reports["rust-go"])
	}
}

func TestCheckDirMissingExpectationsFileIsAnError(t *testing.T) {
	if _, err := ratchet.CheckDir(t.TempDir(), t.TempDir(), []string{"go-go"}); err == nil {
		t.Fatal("want error for missing go-go.txt")
	}
}

func TestVerifyReportsAndFails(t *testing.T) {
	exp, res := t.TempDir(), t.TempDir()
	write(t, exp, "go-go.txt", "TestA\nTestB\n")
	write(t, res, "go-go.json", `{"Action":"pass","Test":"TestA"}`+"\n"+`{"Action":"pass","Test":"TestZ"}`+"\n")
	write(t, exp, "rust-go.txt", "")
	var buf strings.Builder
	err := ratchet.Verify(&buf, exp, res, []string{"go-go", "rust-go"})
	if err == nil {
		t.Fatal("want error")
	}
	out := buf.String()
	for _, want := range []string{"go-go", "REGRESSION TestB", "UNEXPECTED PASS TestZ (add it to go-go.txt)", "rust-go ok"} {
		if !strings.Contains(out, want) {
			t.Errorf("output missing %q:\n%s", want, out)
		}
	}
}

func TestVerifyOKReturnsNil(t *testing.T) {
	exp, res := t.TempDir(), t.TempDir()
	write(t, exp, "rust-go.txt", "")
	var buf strings.Builder
	if err := ratchet.Verify(&buf, exp, res, []string{"rust-go"}); err != nil {
		t.Fatal(err)
	}
}

// With COUNT=2 each test runs twice. A listed test that flaps is a regression
// labelled as a flake; an unlisted one is a warning, not an UNEXPECTED PASS
// (it must not be added while it flaps). Stable tests are judged as before.
func TestVerifyFlagsFlappingTests(t *testing.T) {
	exp, res := t.TempDir(), t.TempDir()
	write(t, exp, "go-rust.txt", "TestFlap\nTestStable\n")
	write(t, res, "go-rust.json", `{"Action":"pass","Test":"TestStable"}
{"Action":"pass","Test":"TestFlap"}
{"Action":"pass","Test":"TestNewFlap"}
{"Action":"pass","Test":"TestStable"}
{"Action":"fail","Test":"TestFlap"}
{"Action":"fail","Test":"TestNewFlap"}
`)
	reports, err := ratchet.CheckDir(exp, res, []string{"go-rust"})
	if err != nil {
		t.Fatal(err)
	}
	r := reports["go-rust"]
	if !slices.Equal(r.Regressions, []string{"TestFlap"}) || len(r.Unexpected) != 0 || !slices.Equal(r.Flaky, []string{"TestFlap", "TestNewFlap"}) {
		t.Fatalf("got %+v", r)
	}
	var buf strings.Builder
	if err := ratchet.Verify(&buf, exp, res, []string{"go-rust"}); err == nil {
		t.Fatal("a listed test that flaps must fail the ratchet")
	}
	for _, want := range []string{
		"REGRESSION TestFlap (flaky: its outcome differed between runs)",
		"FLAKY TestNewFlap (not listed; leave it out until it is stable)",
	} {
		if !strings.Contains(buf.String(), want) {
			t.Errorf("output missing %q:\n%s", want, buf.String())
		}
	}
}

// An unlisted flake alone warns but does not fail the ratchet.
func TestVerifyUnlistedFlakeOnlyWarns(t *testing.T) {
	exp, res := t.TempDir(), t.TempDir()
	write(t, exp, "go-rust.txt", "")
	write(t, res, "go-rust.json", `{"Action":"fail","Test":"TestNewFlap"}
{"Action":"pass","Test":"TestNewFlap"}
`)
	var buf strings.Builder
	if err := ratchet.Verify(&buf, exp, res, []string{"go-rust"}); err != nil {
		t.Fatalf("err = %v\n%s", err, buf.String())
	}
	if !strings.Contains(buf.String(), "FLAKY TestNewFlap") {
		t.Fatalf("missing warning:\n%s", buf.String())
	}
}

// Update adds a combo's stable unlisted passes to its expectations file, in
// byte order (LC_ALL=C), keeping the header and every existing line. Only a
// test that passed every run of at least two (COUNT=2) is added: one run
// cannot tell a flake from a pass.
func TestUpdateAddsStableUnlistedPassesInSortedOrder(t *testing.T) {
	exp, res := t.TempDir(), t.TempDir()
	write(t, exp, "go-rust.txt", "# Only add lines.\n# header two\nTestB\nTestD\n")
	run := `{"Action":"pass","Test":"TestAb"}
{"Action":"pass","Test":"TestA_b"}
{"Action":"pass","Test":"TestB"}
{"Action":"pass","Test":"TestC"}
{"Action":"fail","Test":"TestD"}
`
	write(t, res, "go-rust.json", run+run+`{"Action":"pass","Test":"TestFlap"}
{"Action":"fail","Test":"TestFlap"}
{"Action":"pass","Test":"TestOnce"}
`)
	changes, err := ratchet.Update(exp, res, []string{"go-rust"})
	if err != nil {
		t.Fatal(err)
	}
	got, err := os.ReadFile(filepath.Join(exp, "go-rust.txt"))
	if err != nil {
		t.Fatal(err)
	}
	// TestD regressed but stays listed; TestFlap flapped and TestOnce ran
	// once, so neither is added. '_' (0x5F) sorts before 'b' (0x62).
	if want := "# Only add lines.\n# header two\nTestA_b\nTestAb\nTestB\nTestC\nTestD\n"; string(got) != want {
		t.Fatalf("file =\n%s\nwant\n%s", got, want)
	}
	c := changes["go-rust"]
	if !slices.Equal(c.Added, []string{"TestA_b", "TestAb", "TestC"}) || !slices.Equal(c.Skipped, []string{"TestOnce"}) {
		t.Fatalf("changes = %+v", c)
	}
}

// Nothing to add (or no results at all, e.g. the binary was absent) leaves
// the file byte-for-byte as it was.
func TestUpdateWithoutNewPassesLeavesFileUntouched(t *testing.T) {
	exp, res := t.TempDir(), t.TempDir()
	const body = "# header\nTestA\n"
	write(t, exp, "go-go.txt", body)
	write(t, exp, "rust-go.txt", "")
	write(t, res, "go-go.json", `{"Action":"pass","Test":"TestA"}`+"\n"+`{"Action":"pass","Test":"TestA"}`+"\n")
	changes, err := ratchet.Update(exp, res, []string{"go-go", "rust-go"})
	if err != nil {
		t.Fatal(err)
	}
	for c, want := range map[string]string{"go-go": body, "rust-go": ""} {
		got, _ := os.ReadFile(filepath.Join(exp, c+".txt"))
		if string(got) != want || len(changes[c].Added) != 0 {
			t.Errorf("%s: file %q (want %q), changes %+v", c, got, want, changes[c])
		}
	}
}

func TestUpdateMissingExpectationsFileIsAnError(t *testing.T) {
	if _, err := ratchet.Update(t.TempDir(), t.TempDir(), []string{"go-go"}); err == nil {
		t.Fatal("want error for missing go-go.txt")
	}
}

// A platform lane (crs-82p) expects the Linux list minus its exclusions: a new Linux test is
// expected there too, an excluded test that passes asks to be removed from the exclusions,
// and a listed test that fails is a regression as usual.
func TestVerifyExcludingSubtractsTheExclusions(t *testing.T) {
	exp, excl, res := t.TempDir(), t.TempDir(), t.TempDir()
	write(t, exp, "go-go.txt", "TestA\nTestB\nTestNew\nTestPosix\n")
	write(t, excl, "go-go.exclude", "# windows: see docs\nTestPosix\n")
	write(t, res, "go-go.json", `{"Action":"pass","Test":"TestA"}
{"Action":"pass","Test":"TestNew"}
{"Action":"pass","Test":"TestPosix"}
{"Action":"fail","Test":"TestB"}
`)
	var buf strings.Builder
	err := ratchet.VerifyExcluding(&buf, exp, excl, res, []string{"go-go"})
	if err == nil {
		t.Fatal("want error")
	}
	out := buf.String()
	for _, want := range []string{"REGRESSION TestB", "UNEXPECTED PASS TestPosix (remove it from " + filepath.Join(excl, "go-go.exclude") + ")"} {
		if !strings.Contains(out, want) {
			t.Errorf("output missing %q:\n%s", want, out)
		}
	}
	if strings.Contains(out, "TestNew") || strings.Contains(out, "TestA") {
		t.Errorf("a passing Linux test is expected on the platform:\n%s", out)
	}
}

func TestVerifyExcludingPassesWhenOnlyExclusionsFail(t *testing.T) {
	exp, excl, res := t.TempDir(), t.TempDir(), t.TempDir()
	write(t, exp, "rust-go.txt", "TestA\nTestPosix\n")
	write(t, excl, "rust-go.exclude", "TestPosix\n")
	write(t, res, "rust-go.json", `{"Action":"pass","Test":"TestA"}
{"Action":"fail","Test":"TestPosix"}
`)
	var buf strings.Builder
	if err := ratchet.VerifyExcluding(&buf, exp, excl, res, []string{"rust-go"}); err != nil {
		t.Fatalf("%v\n%s", err, buf.String())
	}
}
