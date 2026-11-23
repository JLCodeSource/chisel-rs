// Package ratchet compares `go test -json` output against an expectations file.
package ratchet

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
)

// Report is the outcome of comparing results with expectations.
type Report struct {
	Regressions []string // expected to pass, did not
	Unexpected  []string // passed, not listed in expectations
}

// OK reports whether the ratchet holds.
func (r Report) OK() bool { return len(r.Regressions) == 0 && len(r.Unexpected) == 0 }

// ParseExpectations parses an expectations file: one test name per line,
// blank lines and #-comments ignored. The result is sorted and de-duplicated.
func ParseExpectations(data []byte) []string {
	var out []string
	sc := bufio.NewScanner(bytes.NewReader(data))
	for sc.Scan() {
		line, _, _ := strings.Cut(sc.Text(), "#")
		if line = strings.TrimSpace(line); line != "" {
			out = append(out, line)
		}
	}
	slices.Sort(out)
	return slices.Compact(out)
}

// Passed returns the sorted names of top-level tests that passed in `go test -json` output.
// Subtests and non-JSON lines are ignored.
func Passed(jsonOut []byte) []string {
	var out []string
	sc := bufio.NewScanner(bytes.NewReader(jsonOut))
	sc.Buffer(nil, 1<<20)
	for sc.Scan() {
		var ev struct{ Action, Test string }
		if json.Unmarshal(sc.Bytes(), &ev) != nil {
			continue
		}
		if ev.Action == "pass" && ev.Test != "" && !strings.Contains(ev.Test, "/") {
			out = append(out, ev.Test)
		}
	}
	slices.Sort(out)
	return slices.Compact(out)
}

// Check compares the expected list with the tests that passed.
func Check(expected, passed []string) Report {
	var r Report
	for _, e := range expected {
		if !slices.Contains(passed, e) {
			r.Regressions = append(r.Regressions, e)
		}
	}
	for _, p := range passed {
		if !slices.Contains(expected, p) {
			r.Unexpected = append(r.Unexpected, p)
		}
	}
	return r
}

// CheckDir checks every combo: expectations come from expectDir/<combo>.txt
// (required) and results from resultsDir/<combo>.json (a missing file means
// nothing passed, e.g. the binary was absent).
func CheckDir(expectDir, resultsDir string, combos []string) (map[string]Report, error) {
	reports := make(map[string]Report, len(combos))
	for _, c := range combos {
		exp, err := os.ReadFile(filepath.Join(expectDir, c+".txt"))
		if err != nil {
			return nil, fmt.Errorf("expectations for %s: %w", c, err)
		}
		res, err := os.ReadFile(filepath.Join(resultsDir, c+".json"))
		if err != nil && !errors.Is(err, fs.ErrNotExist) {
			return nil, fmt.Errorf("results for %s: %w", c, err)
		}
		reports[c] = Check(ParseExpectations(exp), Passed(res))
	}
	return reports, nil
}

// Verify runs CheckDir, prints a line per combo (and per offending test) to w,
// and returns an error if any combo breaks the ratchet.
func Verify(w io.Writer, expectDir, resultsDir string, combos []string) error {
	reports, err := CheckDir(expectDir, resultsDir, combos)
	if err != nil {
		return err
	}
	var bad []string
	for _, c := range combos {
		r := reports[c]
		if r.OK() {
			fmt.Fprintf(w, "%s ok\n", c)
			continue
		}
		bad = append(bad, c)
		fmt.Fprintf(w, "%s FAIL\n", c)
		for _, n := range r.Regressions {
			fmt.Fprintf(w, "  REGRESSION %s\n", n)
		}
		for _, n := range r.Unexpected {
			fmt.Fprintf(w, "  UNEXPECTED PASS %s (add it to %s.txt)\n", n, c)
		}
	}
	if len(bad) > 0 {
		return fmt.Errorf("ratchet violated for: %s", strings.Join(bad, ", "))
	}
	return nil
}
