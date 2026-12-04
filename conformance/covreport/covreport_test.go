package covreport

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const percentSample = "\tgithub.com/jpillora/chisel\t\tcoverage: 58.5% of statements\n" +
	"\tgithub.com/jpillora/chisel/client\t\tcoverage: 86.8% of statements\n" +
	"\tgithub.com/jpillora/chisel/share/tunnel\t\tcoverage: 25.9% of statements\n"

const funcSample = "github.com/jpillora/chisel/main.go:33:\t\t\t\t\tmain\t\t\t\t\t56.5%\n" +
	"github.com/jpillora/chisel/main.go:91:\t\t\t\t\thasHelpFlag\t\t\t\t0.0%\n" +
	"github.com/jpillora/chisel/share/tunnel/wg.go:37:\t\t\t*waitGroup.Wait\t\t\t\t100.0%\n" +
	"github.com/jpillora/chisel/share/tunnel/tunnel.go:187:\t\tkeepAliveLoop\t\t\t\t0.0%\n" +
	"github.com/jpillora/chisel/share/cio/pipe.go:5:\t\tPipe\t\t\t\t0.0%\n" +
	"total\t\t\t\t\t\t\t\t(statements)\t\t\t\t51.9%\n"

func TestParsePercent(t *testing.T) {
	got, err := ParsePercent(percentSample)
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 3 || got[0].Pkg != "github.com/jpillora/chisel" || got[0].Percent != 58.5 || got[2].Percent != 25.9 {
		t.Fatalf("unexpected: %+v", got)
	}
}

func TestParseFunc(t *testing.T) {
	got, err := ParseFunc(funcSample)
	if err != nil {
		t.Fatal(err)
	}
	if len(got.Funcs) != 5 || got.Total != 51.9 {
		t.Fatalf("funcs=%d total=%v", len(got.Funcs), got.Total)
	}
	f := got.Funcs[1]
	if f.Pkg != "github.com/jpillora/chisel" || f.File != "main.go" || f.Line != 91 || f.Name != "hasHelpFlag" || f.Percent != 0 {
		t.Fatalf("unexpected: %+v", f)
	}
	if got.Funcs[2].Pkg != "github.com/jpillora/chisel/share/tunnel" || got.Funcs[2].Name != "*waitGroup.Wait" {
		t.Fatalf("unexpected: %+v", got.Funcs[2])
	}
}

func TestParseRejectsGarbage(t *testing.T) {
	if _, err := ParsePercent("nonsense\n"); err == nil {
		t.Fatal("want error")
	}
	if _, err := ParseFunc("a b\n"); err == nil {
		t.Fatal("want error")
	}
}

func TestUserFacing(t *testing.T) {
	for pkg, want := range map[string]bool{
		"github.com/jpillora/chisel":                  true,
		"github.com/jpillora/chisel/client":           true,
		"github.com/jpillora/chisel/server":           true,
		"github.com/jpillora/chisel/share/tunnel":     true,
		"github.com/jpillora/chisel/share/settings":   true,
		"github.com/jpillora/chisel/share/cio":        false,
		"github.com/jpillora/chisel/share":            false,
		"github.com/jpillora/chisel/share/tunnelling": false,
	} {
		if UserFacing(pkg) != want {
			t.Errorf("UserFacing(%q) != %v", pkg, want)
		}
	}
}

func TestMissingPackages(t *testing.T) {
	pkgs, _ := ParsePercent(percentSample)
	got := MissingPackages(pkgs)
	want := []string{"github.com/jpillora/chisel/server", "github.com/jpillora/chisel/share/settings"}
	if strings.Join(got, ",") != strings.Join(want, ",") {
		t.Fatalf("got %v want %v", got, want)
	}
}

func TestReportListsPackagesAndUncoveredUserFacingFuncs(t *testing.T) {
	pkgs, _ := ParsePercent(percentSample)
	fr, _ := ParseFunc(funcSample)
	r := Report(pkgs, fr, nil)
	for _, want := range []string{
		"# Go coverage report",
		"| `github.com/jpillora/chisel/client` | 86.8% |",
		"51.9%",
		"main.go:91", "hasHelpFlag",
		"tunnel.go:187", "keepAliveLoop",
	} {
		if !strings.Contains(r, want) {
			t.Errorf("report missing %q:\n%s", want, r)
		}
	}
	// Covered and non-user-facing functions are not listed as gaps.
	for _, bad := range []string{"waitGroup.Wait", "Pipe"} {
		if strings.Contains(r, bad) {
			t.Errorf("report should not list %q", bad)
		}
	}
}

// profileSample is `covdata textfmt` output for funcSample: main (main.go:33, 56.5%) ran
// lines 33-40 but never the block at 41-43, nor the one at 45-46, nor line 50. The same block can
// appear more than once (one line per counter set); a later line with a count wins.
const profileSample = "mode: set\n" +
	"github.com/jpillora/chisel/main.go:33.13,40.2 6 1\n" +
	"github.com/jpillora/chisel/main.go:41.20,43.3 2 0\n" +
	"github.com/jpillora/chisel/main.go:43.3,44.10 1 1\n" +
	"github.com/jpillora/chisel/main.go:45.4,46.12 2 0\n" +
	"github.com/jpillora/chisel/main.go:47.2,48.9 1 0\n" +
	"github.com/jpillora/chisel/main.go:47.2,48.9 1 1\n" +
	"github.com/jpillora/chisel/main.go:50.2,50.9 1 0\n" +
	"github.com/jpillora/chisel/share/tunnel/wg.go:37.30,39.2 2 1\n"

// fakeCovdata returns a Generate runner serving canned covdata output and
// recording each call's args in calls (if non-nil). textfmt writes profileSample to its -o file.
func fakeCovdata(percent string, calls *[][]string) func(...string) (string, error) {
	return func(args ...string) (string, error) {
		if calls != nil {
			*calls = append(*calls, args)
		}
		switch args[0] {
		case "percent":
			return percent, nil
		case "func":
			return funcSample, nil
		case "textfmt":
			for _, a := range args {
				if out, ok := strings.CutPrefix(a, "-o="); ok {
					return "", os.WriteFile(out, []byte(profileSample), 0o644)
				}
			}
		}
		return "", nil
	}
}

func TestGenerateWritesReportFiles(t *testing.T) {
	out := t.TempDir()
	var calls [][]string
	all := percentSample + "\tgithub.com/jpillora/chisel/server\t\tcoverage: 71.6% of statements\n" +
		"\tgithub.com/jpillora/chisel/share/settings\t\tcoverage: 69.1% of statements\n"
	if err := Generate("/cov", out, "", fakeCovdata(all, &calls)); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"report.md", "percent.txt", "func.txt"} {
		b, err := os.ReadFile(filepath.Join(out, name))
		if err != nil || len(b) == 0 {
			t.Errorf("%s missing or empty: %v", name, err)
		}
	}
	if len(calls) < 3 || calls[0][1] != "-i=/cov" {
		t.Fatalf("covdata not pointed at the cover dir: %v", calls)
	}
}

func TestGenerateFailsWhenUserFacingPackagesMissing(t *testing.T) {
	// percentSample has no server and no share/settings.
	err := Generate("/cov", t.TempDir(), "", fakeCovdata(percentSample, nil))
	if err == nil || !strings.Contains(err.Error(), "share/settings") {
		t.Fatalf("want missing-package error, got %v", err)
	}
}

// A partially covered function hides its untested branches from the 0% list, so the report
// lists each one's never-executed lines (crs-1i1).
func TestReportListsUncoveredBlocksOfPartiallyCoveredFuncs(t *testing.T) {
	out := t.TempDir()
	all := percentSample + "\tgithub.com/jpillora/chisel/server\t\tcoverage: 71.6% of statements\n" +
		"\tgithub.com/jpillora/chisel/share/settings\t\tcoverage: 69.1% of statements\n"
	if err := Generate("/cov", out, "", fakeCovdata(all, nil)); err != nil {
		t.Fatal(err)
	}
	b, _ := os.ReadFile(filepath.Join(out, "report.md"))
	r := string(b)
	for _, want := range []string{"`main.go:41-43`", "`main.go:45-46`", "`main.go:50`"} {
		if !strings.Contains(r, want) {
			t.Errorf("report missing the gap %s in main:\n%s", want, r)
		}
	}
	// Executed blocks are not gaps, including one a later counter set ran (47-48).
	for _, bad := range []string{"main.go:33-40", "main.go:47-48", "wg.go:37"} {
		if strings.Contains(r, bad) {
			t.Errorf("report lists executed lines %s:\n%s", bad, r)
		}
	}
	// A one-line gap is named by its line, not as a range.
	if strings.Contains(r, "main.go:50-50") {
		t.Errorf("one-line gap written as a range:\n%s", r)
	}
}

// behaviourSample is a docs/behaviour.md excerpt: Go source citations are relative to
// upstream/chisel, as ranges, lists, or both.
const behaviourSample = `| ID | Behaviour | Go source | Conformance | Rust today |
|---|---|---|---|---|
| B-001 | version | ` + "`main.go:45-48,104-114`" + ` | T | ✅ |
| B-024 | key deprecation | ` + "`main.go:42`" + ` | T | ✅ |
| B-099 | other file | ` + "`server/main.go:41-46`" + ` | T | ✅ |
| B-100 | later lines | ` + "`main.go:120`" + ` | T | ✅ |

| ID | Variable | Read by | Default | Go source | Conformance | Rust today |
|---|---|---|---|---|---|---|
| B-152 | ` + "`PORT`" + ` | server | ` + "`8080`" + ` | ` + "`main.go:46`" + ` | T | ✅ |
`

// Each gap names the B-items whose cited Go source overlaps it, so a reader sees which
// documented behaviour the untested lines belong to.
func TestReportMapsGapsToBehaviourItems(t *testing.T) {
	out := t.TempDir()
	doc := filepath.Join(t.TempDir(), "behaviour.md")
	if err := os.WriteFile(doc, []byte(behaviourSample), 0o644); err != nil {
		t.Fatal(err)
	}
	all := percentSample + "\tgithub.com/jpillora/chisel/server\t\tcoverage: 71.6% of statements\n" +
		"\tgithub.com/jpillora/chisel/share/settings\t\tcoverage: 69.1% of statements\n"
	if err := Generate("/cov", out, doc, fakeCovdata(all, nil)); err != nil {
		t.Fatal(err)
	}
	b, _ := os.ReadFile(filepath.Join(out, "report.md"))
	r := string(b)
	// The environment table has its Go source in the fifth column, not the third.
	for _, want := range []string{"`main.go:41-43` (B-024)", "`main.go:45-46` (B-001, B-152)"} {
		if !strings.Contains(r, want) {
			t.Errorf("report missing %s:\n%s", want, r)
		}
	}
	// server/main.go is another file, and main.go:120 is outside both gaps.
	for _, bad := range []string{"B-099", "B-100"} {
		if strings.Contains(r, bad) {
			t.Errorf("report maps a gap to %s:\n%s", bad, r)
		}
	}
}
