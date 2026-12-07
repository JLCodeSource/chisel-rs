package ratchet_test

import (
	"bytes"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"testing"

	"github.com/jpillora/chisel/conformance/matrix"
	"github.com/jpillora/chisel/conformance/ratchet"
)

// expectationsPath is a file (or glob) inside conformance/expectations.
func expectationsPath(name string) string {
	return filepath.Join("..", "expectations", name)
}

func TestEveryComboHasAnExpectationsFile(t *testing.T) {
	for _, c := range matrix.Combos() {
		if _, err := os.Stat(expectationsPath(c.Name() + ".txt")); err != nil {
			t.Errorf("%s: %v", c.Name(), err)
		}
	}
}

// The extension lane (EXT=1, decision 0005 §6) has its own file per combo. go-go's stays
// empty: no extension test applies when neither side is chisel-rs.
func TestEveryComboHasAnExtExpectationsFile(t *testing.T) {
	for _, c := range matrix.Combos() {
		data, err := os.ReadFile(expectationsPath(filepath.Join("ext", c.Name()+".txt")))
		if err != nil {
			t.Errorf("%s: %v", c.Name(), err)
			continue
		}
		if c.Name() == "go-go" && len(ratchet.ParseExpectations(data)) > 0 {
			t.Errorf("ext/go-go.txt lists %v: extension tests need a chisel-rs side", ratchet.ParseExpectations(data))
		}
	}
}

// Every test of the extension suite is expected in at least one combo, so none can be
// skipped everywhere unnoticed.
func TestEveryExtTestIsExpectedSomewhere(t *testing.T) {
	re := regexp.MustCompile(`(?m)^func (Test\w+)\(t \*testing\.T\)`)
	files, _ := filepath.Glob(filepath.Join("..", "ext", "*_test.go"))
	if len(files) == 0 {
		t.Fatal("no tests in conformance/ext")
	}
	listed := map[string]bool{}
	for _, c := range matrix.Combos() {
		data, _ := os.ReadFile(expectationsPath(filepath.Join("ext", c.Name()+".txt")))
		for _, n := range ratchet.ParseExpectations(data) {
			listed[n] = true
		}
	}
	for _, f := range files {
		b, err := os.ReadFile(f)
		if err != nil {
			t.Fatal(err)
		}
		for _, m := range re.FindAllSubmatch(b, -1) {
			if !listed[string(m[1])] {
				t.Errorf("%s is in no expectations/ext/<combo>.txt", m[1])
			}
		}
	}
}

// A platform lane (crs-82p) expects the Linux list minus expectations/<os>/<combo>.exclude.
// Each combo has one, and every excluded test is one the Linux list expects: an exclusion
// that names nothing (a renamed or deleted test) is stale.
func TestPlatformExclusionsExistAndNameLinuxTests(t *testing.T) {
	for _, lane := range matrix.PlatformLanes {
		for _, c := range matrix.Combos() {
			ex, err := os.ReadFile(expectationsPath(filepath.Join(lane, c.Name()+".exclude")))
			if err != nil {
				t.Errorf("%s %s: %v", lane, c.Name(), err)
				continue
			}
			linux, err := os.ReadFile(expectationsPath(c.Name() + ".txt"))
			if err != nil {
				t.Fatal(err)
			}
			want := ratchet.ParseExpectations(linux)
			for _, n := range ratchet.ParseExpectations(ex) {
				if !slices.Contains(want, n) {
					t.Errorf("%s/%s.exclude: %s is not in %s.txt", lane, c.Name(), n, c.Name())
				}
			}
		}
	}
}

// The parity suite is implementation-blind (decision 0005 §6): only conformance/ext may ask
// which side is chisel-rs.
func TestParitySuiteNeverReadsTheImplementation(t *testing.T) {
	files, _ := filepath.Glob(filepath.Join("..", "*_test.go"))
	for _, f := range files {
		b, err := os.ReadFile(f)
		if err != nil {
			t.Fatal(err)
		}
		for _, banned := range []string{"CHISEL_CLIENT_IMPL", "CHISEL_SERVER_IMPL", "ClientImpl(", "ServerImpl(", "RequireCombo(", "--extended", "Extended("} {
			if bytes.Contains(b, []byte(banned)) {
				t.Errorf("%s uses %s: extension tests belong in conformance/ext", f, banned)
			}
		}
	}
}

// go-go is the reference: it must list every test in the suite.
func TestGoGoExpectsEveryTest(t *testing.T) {
	re := regexp.MustCompile(`(?m)^func (Test\w+)\(t \*testing\.T\)`)
	files, _ := filepath.Glob(filepath.Join("..", "*_test.go"))
	var all []string
	for _, f := range files {
		if strings.HasPrefix(filepath.Base(f), "slow_") {
			continue // the slow lane has its own expectations (expectations/slow)
		}
		b, err := os.ReadFile(f)
		if err != nil {
			t.Fatal(err)
		}
		for _, m := range re.FindAllSubmatch(b, -1) {
			all = append(all, string(m[1]))
		}
	}
	slices.Sort(all)
	data, err := os.ReadFile(expectationsPath("go-go.txt"))
	if err != nil {
		t.Fatal(err)
	}
	if got := ratchet.ParseExpectations(data); !slices.Equal(got, all) {
		t.Fatalf("go-go.txt = %v\nwant every test = %v", got, all)
	}
}

// Expectations files are kept in byte order (LC_ALL=C sort) so that PRs adding
// tests touch different lines and merge without conflicts. Layout: an optional
// leading header of "#" comment lines, then one test name per line, strictly
// ascending (so no duplicates), ending in a newline.
func TestExpectationsFilesAreSortedAndUnique(t *testing.T) {
	files, err := filepath.Glob(expectationsPath("*.txt"))
	slow, _ := filepath.Glob(expectationsPath("slow/*.txt"))
	files = append(files, slow...)
	ext, _ := filepath.Glob(expectationsPath("ext/*.txt"))
	files = append(files, ext...)
	for _, lane := range matrix.PlatformLanes {
		more, _ := filepath.Glob(expectationsPath(lane + "/*.exclude"))
		files = append(files, more...)
	}
	if err != nil || len(files) == 0 {
		t.Fatalf("no expectations files: %v", err)
	}
	for _, f := range files {
		data, err := os.ReadFile(f)
		if err != nil {
			t.Fatal(err)
		}
		if len(data) > 0 && !bytes.HasSuffix(data, []byte("\n")) {
			t.Errorf("%s: missing trailing newline", f)
		}
		prev, header := "", true
		for i, line := range strings.Split(strings.TrimSuffix(string(data), "\n"), "\n") {
			if header && strings.HasPrefix(line, "#") {
				continue
			}
			header = false
			switch {
			case line == "" || strings.HasPrefix(line, "#") || strings.TrimSpace(line) != line:
				t.Errorf("%s:%d: %q: only a leading # header and bare test names are allowed", f, i+1, line)
			case line == prev:
				t.Errorf("%s:%d: duplicate %q", f, i+1, line)
			case line < prev:
				t.Errorf("%s:%d: %q sorts before %q; insert in sorted position (LC_ALL=C sort)", f, i+1, line, prev)
			}
			prev = line
		}
	}
}

// Every platform exclusion has its reason in docs/conformance-platforms.md: the test is named
// there, in the table for its platform.
func TestPlatformExclusionsAreDocumented(t *testing.T) {
	doc, err := os.ReadFile(filepath.Join("..", "..", "docs", "conformance-platforms.md"))
	if err != nil {
		t.Fatal(err)
	}
	sections := map[string]string{"macos": "### macOS", "windows": "### Windows"}
	for _, lane := range matrix.PlatformLanes {
		start := strings.Index(string(doc), sections[lane]+"\n")
		if start < 0 {
			t.Fatalf("docs/conformance-platforms.md has no %q section", sections[lane])
		}
		section := string(doc[start:])
		if end := strings.Index(section[1:], "\n### "); end >= 0 {
			section = section[:end+1]
		}
		for _, c := range matrix.Combos() {
			ex, err := os.ReadFile(expectationsPath(filepath.Join(lane, c.Name()+".exclude")))
			if err != nil {
				t.Fatal(err)
			}
			for _, n := range ratchet.ParseExpectations(ex) {
				if !strings.Contains(section, "`"+n+"`") {
					t.Errorf("%s/%s.exclude: %s has no reason under %q", lane, c.Name(), n, sections[lane])
				}
			}
		}
	}
}
