// Package ratchet compares `go test -json` output against an expectations file.
package ratchet

import (
	"bufio"
	"bytes"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"github.com/jpillora/chisel/conformance/outcome"
)

// Report is the outcome of comparing results with expectations.
type Report struct {
	Regressions []string // expected to pass, did not
	Unexpected  []string // passed, not listed in expectations
	Flaky       []string // outcome differed between runs (COUNT>1); a listed one is also a regression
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
	return outcome.Passed(outcome.Parse(jsonOut))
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

// Findings returns one line per offending test of combo: regressions (marked
// when the test flapped), unexpected passes, and unlisted flaky tests, which
// only warn.
func (r Report) Findings(combo string) []string {
	var out []string
	for _, n := range r.Regressions {
		if slices.Contains(r.Flaky, n) {
			out = append(out, fmt.Sprintf("REGRESSION %s (flaky: its outcome differed between runs)", n))
		} else {
			out = append(out, "REGRESSION "+n)
		}
	}
	for _, n := range r.Unexpected {
		out = append(out, fmt.Sprintf("UNEXPECTED PASS %s (add it to %s.txt)", n, combo))
	}
	for _, n := range r.Flaky {
		if !slices.Contains(r.Regressions, n) {
			out = append(out, fmt.Sprintf("FLAKY %s (not listed; leave it out until it is stable)", n))
		}
	}
	return out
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
		tests, _, err := outcome.ReadResults(resultsDir, c)
		if err != nil {
			return nil, fmt.Errorf("results for %s: %w", c, err)
		}
		r := Check(ParseExpectations(exp), outcome.Passed(tests))
		r.Flaky = outcome.Flaky(tests)
		reports[c] = r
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
		} else {
			bad = append(bad, c)
			fmt.Fprintf(w, "%s FAIL\n", c)
		}
		for _, line := range r.Findings(c) {
			fmt.Fprintf(w, "  %s\n", line)
		}
	}
	if len(bad) > 0 {
		return fmt.Errorf("ratchet violated for: %s", strings.Join(bad, ", "))
	}
	return nil
}
