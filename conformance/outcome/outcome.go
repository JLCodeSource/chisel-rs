// Package outcome reads conformance results: the `go test -json` output that
// cmd/matrix writes per combo. It is the one parser of that format for the
// tooling (the ratchet gate and the CI summary).
package outcome

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
)

// Status is how a top-level test ended.
type Status string

const (
	Pass Status = "pass"
	Fail Status = "fail"
	Skip Status = "skip"
	// Unfinished: the test started but has no result, because the suite
	// timed out or the test binary exited. go test then emits only a
	// package-level "fail".
	Unfinished Status = "unfinished"
)

// Test is the outcome of one top-level test. Subtests count towards their
// parent.
type Test struct {
	Name   string
	Status Status
	// Error is the first test-authored output line (file.go:N: message) of
	// the test or its subtests, without go test's own framing; empty if none.
	Error string
}

// Parse returns one Test per run of each top-level test (go test -count=n
// runs each n times), in the order the runs finished, followed by any runs
// that never finished, in the order their tests first started. Package-level
// events and non-JSON lines are ignored.
func Parse(jsonOut []byte) []Test {
	firstErr := map[string]string{}
	started, finished := map[string]int{}, map[string]int{}
	var order []string // top-level tests in the order they first started
	var out []Test
	sc := bufio.NewScanner(bytes.NewReader(jsonOut))
	sc.Buffer(nil, 1<<20)
	for sc.Scan() {
		var ev struct{ Action, Test, Output string }
		if json.Unmarshal(sc.Bytes(), &ev) != nil || ev.Test == "" {
			continue
		}
		top, _, sub := strings.Cut(ev.Test, "/")
		switch ev.Action {
		case "run":
			if !sub {
				if started[top] == 0 {
					order = append(order, top)
				}
				started[top]++
			}
		case "output":
			if _, seen := firstErr[top]; !seen {
				if line := errorLine(ev.Output); line != "" {
					firstErr[top] = line
				}
			}
		case "pass", "fail", "skip":
			if !sub {
				finished[top]++
				out = append(out, Test{Name: top, Status: Status(ev.Action), Error: firstErr[top]})
			}
		}
	}
	for _, name := range order {
		for range started[name] - finished[name] {
			out = append(out, Test{Name: name, Status: Unfinished, Error: firstErr[name]})
		}
	}
	return out
}

// errorLine returns the trimmed line if it is test-authored output (a
// file.go:N: message), not go test's own === RUN / --- FAIL framing.
func errorLine(s string) string {
	s = strings.TrimSpace(s)
	if s == "" || strings.HasPrefix(s, "===") || strings.HasPrefix(s, "---") ||
		s == "FAIL" || s == "PASS" || strings.HasPrefix(s, "exit status") {
		return ""
	}
	return s
}

// Passed returns the sorted names of the tests that passed in every run.
func Passed(tests []Test) []string {
	return names(tests, func(statuses []Status) bool {
		return !slices.ContainsFunc(statuses, func(s Status) bool { return s != Pass })
	})
}

// Flaky returns the sorted names of the tests whose outcome differed between
// runs (e.g. passed, then failed or never finished). One run cannot flap.
func Flaky(tests []Test) []string {
	return names(tests, func(statuses []Status) bool {
		return slices.ContainsFunc(statuses, func(s Status) bool { return s != statuses[0] })
	})
}

// Runs returns how many times each top-level test ran, finished or not.
func Runs(tests []Test) map[string]int {
	runs := map[string]int{}
	for _, t := range tests {
		runs[t.Name]++
	}
	return runs
}

// names returns the sorted names of the tests whose statuses over all their
// runs satisfy keep.
func names(tests []Test, keep func([]Status) bool) []string {
	runs := map[string][]Status{}
	for _, t := range tests {
		runs[t.Name] = append(runs[t.Name], t.Status)
	}
	var out []string
	for name, statuses := range runs {
		if keep(statuses) {
			out = append(out, name)
		}
	}
	slices.Sort(out)
	return out
}

// Failed returns the tests that failed or never finished, in Parse order.
func Failed(tests []Test) []Test {
	var out []Test
	for _, t := range tests {
		if t.Status == Fail || t.Status == Unfinished {
			out = append(out, t)
		}
	}
	return out
}

// ReadResults parses dir/<combo>.json. ok is false, with no error, when the
// file does not exist: the combo did not run (e.g. its binary was absent).
func ReadResults(dir, combo string) (tests []Test, ok bool, err error) {
	data, err := os.ReadFile(filepath.Join(dir, combo+".json"))
	if errors.Is(err, fs.ErrNotExist) {
		return nil, false, nil
	}
	if err != nil {
		return nil, false, err
	}
	return Parse(data), true, nil
}
