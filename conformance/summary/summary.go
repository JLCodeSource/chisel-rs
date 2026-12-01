// Package summary turns conformance results (`go test -json` per combo) plus
// the ratchet verdict into a short human-readable report for CI logs and
// $GITHUB_STEP_SUMMARY.
package summary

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
	"strings"

	"github.com/jpillora/chisel/conformance/ratchet"
)

// Failure is a failed top-level test and the first line of its output that
// looks like an error.
type Failure struct{ Test, Error string }

// Failures returns the failed top-level tests in jsonOut, in order of failure.
// Subtest output counts towards its parent; non-JSON lines are ignored.
func Failures(jsonOut []byte) []Failure {
	first := map[string]string{}
	var out []Failure
	sc := bufio.NewScanner(bytes.NewReader(jsonOut))
	sc.Buffer(nil, 1<<20)
	for sc.Scan() {
		var ev struct{ Action, Test, Output string }
		if json.Unmarshal(sc.Bytes(), &ev) != nil || ev.Test == "" {
			continue
		}
		top, _, sub := strings.Cut(ev.Test, "/")
		switch ev.Action {
		case "output":
			if _, seen := first[top]; !seen {
				if line := errorLine(ev.Output); line != "" {
					first[top] = line
				}
			}
		case "fail":
			if !sub {
				msg := first[top]
				if msg == "" {
					msg = "(no output)"
				}
				out = append(out, Failure{top, msg})
			}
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

// Render writes one section per combo: its failing tests with their first
// error line, then the ratchet's REGRESSION / UNEXPECTED PASS findings.
func Render(w io.Writer, expectDir, resultsDir string, combos []string) error {
	reports, err := ratchet.CheckDir(expectDir, resultsDir, combos)
	if err != nil {
		return err
	}
	for _, c := range combos {
		fmt.Fprintf(w, "### %s\n\n", c)
		res, err := os.ReadFile(filepath.Join(resultsDir, c+".json"))
		if errors.Is(err, fs.ErrNotExist) {
			fmt.Fprintln(w, "no results (the matrix job did not produce them)")
			fmt.Fprintln(w)
		} else if err != nil {
			return err
		} else {
			fails := Failures(res)
			fmt.Fprintf(w, "%d failing test(s)\n\n", len(fails))
			for _, f := range fails {
				fmt.Fprintf(w, "- `%s`: %s\n", f.Test, f.Error)
			}
			if len(fails) > 0 {
				fmt.Fprintln(w)
			}
		}
		r := reports[c]
		for _, n := range r.Regressions {
			fmt.Fprintf(w, "- REGRESSION %s\n", n)
		}
		for _, n := range r.Unexpected {
			fmt.Fprintf(w, "- UNEXPECTED PASS %s (add it to %s.txt)\n", n, c)
		}
		if len(r.Regressions)+len(r.Unexpected) > 0 {
			fmt.Fprintln(w)
		}
	}
	return nil
}
