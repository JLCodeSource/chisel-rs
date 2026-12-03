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

// Parse returns the top-level tests in jsonOut in the order they finished,
// followed by any unfinished ones in the order they started. Package-level
// events and non-JSON lines are ignored.
func Parse(jsonOut []byte) []Test {
	firstErr := map[string]string{}
	started, finished := map[string]bool{}, map[string]bool{}
	var order []string // top-level tests in the order they started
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
			if !sub && !started[top] {
				started[top] = true
				order = append(order, top)
			}
		case "output":
			if _, seen := firstErr[top]; !seen {
				if line := errorLine(ev.Output); line != "" {
					firstErr[top] = line
				}
			}
		case "pass", "fail", "skip":
			if !sub {
				finished[top] = true
				out = append(out, Test{Name: top, Status: Status(ev.Action), Error: firstErr[top]})
			}
		}
	}
	for _, name := range order {
		if !finished[name] {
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

// Passed returns the sorted, de-duplicated names of the tests that passed.
func Passed(tests []Test) []string {
	var out []string
	for _, t := range tests {
		if t.Status == Pass {
			out = append(out, t.Name)
		}
	}
	slices.Sort(out)
	return slices.Compact(out)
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
