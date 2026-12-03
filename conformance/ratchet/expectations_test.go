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
	dirs := []string{""}
	for _, lane := range matrix.PlatformLanes {
		dirs = append(dirs, lane) // the macOS and Windows lanes (crs-82p) have their own files
	}
	for _, dir := range dirs {
		for _, c := range matrix.Combos() {
			if _, err := os.Stat(expectationsPath(filepath.Join(dir, c.Name()+".txt"))); err != nil {
				t.Errorf("%s: %v", c.Name(), err)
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
	for _, sub := range append([]string{"slow"}, matrix.PlatformLanes...) {
		more, _ := filepath.Glob(expectationsPath(sub + "/*.txt"))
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
