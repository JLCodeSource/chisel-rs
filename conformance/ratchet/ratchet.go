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

	// fixUnexpected says what to do about an unexpected pass, when it is not "add it to
	// <combo>.txt" (a platform lane: remove it from its exclusions).
	fixUnexpected string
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
	fix := r.fixUnexpected
	if fix == "" {
		fix = fmt.Sprintf("add it to %s.txt", combo)
	}
	for _, n := range r.Unexpected {
		out = append(out, fmt.Sprintf("UNEXPECTED PASS %s (%s)", n, fix))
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
	return CheckDirExcluding(expectDir, "", resultsDir, combos)
}

// CheckDirExcluding is CheckDir for a platform lane (crs-82p): each combo expects
// expectDir/<combo>.txt minus excludeDir/<combo>.exclude (required when excludeDir is set),
// so a test added to the Linux lists is expected on the platform too. "" means no exclusions.
func CheckDirExcluding(expectDir, excludeDir, resultsDir string, combos []string) (map[string]Report, error) {
	reports := make(map[string]Report, len(combos))
	for _, name := range combos {
		c, err := load(expectDir, excludeDir, resultsDir, name)
		if err != nil {
			return nil, err
		}
		reports[name] = c.report()
	}
	return reports, nil
}

// combo is one combo's expectations file and results, as CheckDir and Update
// read them.
type combo struct {
	path     string // expectDir/<combo>.txt
	raw      []byte // its contents
	expected []string
	tests    []outcome.Test // empty if the combo has no results
	exclude  string         // excludeDir/<combo>.exclude, if the lane has exclusions
}

func load(expectDir, excludeDir, resultsDir, name string) (combo, error) {
	path := filepath.Join(expectDir, name+".txt")
	raw, err := os.ReadFile(path)
	if err != nil {
		return combo{}, fmt.Errorf("expectations for %s: %w", name, err)
	}
	expected := ParseExpectations(raw)
	var exclude string
	if excludeDir != "" {
		exclude = filepath.Join(excludeDir, name+".exclude")
		ex, err := os.ReadFile(exclude)
		if err != nil {
			return combo{}, fmt.Errorf("exclusions for %s: %w", name, err)
		}
		excluded := ParseExpectations(ex)
		expected = slices.DeleteFunc(expected, func(n string) bool { return slices.Contains(excluded, n) })
	}
	tests, _, err := outcome.ReadResults(resultsDir, name)
	if err != nil {
		return combo{}, fmt.Errorf("results for %s: %w", name, err)
	}
	return combo{path: path, raw: raw, expected: expected, tests: tests, exclude: exclude}, nil
}

func (c combo) report() Report {
	r := Check(c.expected, outcome.Passed(c.tests))
	r.Flaky = outcome.Flaky(c.tests)
	if c.exclude != "" {
		r.fixUnexpected = "remove it from " + c.exclude
	}
	return r
}

// Changes is what Update did to one combo's expectations file.
type Changes struct {
	Added   []string // stable unlisted passes, now listed
	Skipped []string // unlisted passes from a single run: not added (rerun with COUNT=2)
}

// Update adds each combo's unlisted passes to expectDir/<combo>.txt, keeping
// the # header and every existing line, with the names in byte order
// (LC_ALL=C). Only a test that passed every run of at least two is added, so
// a flaky test, or one seen in a single run, never is. A file with nothing to
// add is not rewritten.
func Update(expectDir, resultsDir string, combos []string) (map[string]Changes, error) {
	changes := make(map[string]Changes, len(combos))
	for _, name := range combos {
		c, err := load(expectDir, "", resultsDir, name)
		if err != nil {
			return nil, err
		}
		runs := outcome.Runs(c.tests)
		var ch Changes
		for _, n := range c.report().Unexpected {
			if runs[n] >= 2 {
				ch.Added = append(ch.Added, n)
			} else {
				ch.Skipped = append(ch.Skipped, n)
			}
		}
		changes[name] = ch
		if len(ch.Added) > 0 {
			if err := os.WriteFile(c.path, insertSorted(c.raw, ch.Added), 0o644); err != nil {
				return nil, err
			}
		}
	}
	return changes, nil
}

// insertSorted adds names to an expectations file: its leading # header
// stays first, then the existing and new names together in byte order. No
// line is removed.
func insertSorted(data []byte, names []string) []byte {
	var lines []string
	if len(data) > 0 {
		lines = strings.Split(strings.TrimSuffix(string(data), "\n"), "\n")
	}
	h := 0
	for h < len(lines) && strings.HasPrefix(lines[h], "#") {
		h++
	}
	body := append(slices.Clone(lines[h:]), names...)
	slices.Sort(body)
	return []byte(strings.Join(append(lines[:h:h], body...), "\n") + "\n")
}

// Verify runs CheckDir, prints a line per combo (and per offending test) to w,
// and returns an error if any combo breaks the ratchet.
func Verify(w io.Writer, expectDir, resultsDir string, combos []string) error {
	return VerifyExcluding(w, expectDir, "", resultsDir, combos)
}

// VerifyExcluding is Verify for a platform lane: see CheckDirExcluding.
func VerifyExcluding(w io.Writer, expectDir, excludeDir, resultsDir string, combos []string) error {
	reports, err := CheckDirExcluding(expectDir, excludeDir, resultsDir, combos)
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
