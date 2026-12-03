// Package summary turns conformance results (`go test -json` per combo) plus
// the ratchet verdict into a short human-readable report for CI logs and
// $GITHUB_STEP_SUMMARY.
package summary

import (
	"fmt"
	"io"

	"github.com/jpillora/chisel/conformance/outcome"
	"github.com/jpillora/chisel/conformance/ratchet"
)

// Failure is a failed top-level test and the first line of its output that
// looks like an error.
type Failure struct{ Test, Error string }

// Failures returns the failed top-level tests in jsonOut, in order of failure,
// then any that never finished (the suite timed out or the binary exited).
// Subtest output counts towards its parent; non-JSON lines are ignored.
func Failures(jsonOut []byte) []Failure {
	var out []Failure
	for _, t := range outcome.Failed(outcome.Parse(jsonOut)) {
		out = append(out, failure(t))
	}
	return out
}

// failure labels a failed or unfinished test with its first error line.
func failure(t outcome.Test) Failure {
	const unfinished = "did not finish (timed out or exited)"
	switch {
	case t.Status == outcome.Unfinished && t.Error != "":
		return Failure{t.Name, unfinished + ": " + t.Error}
	case t.Status == outcome.Unfinished:
		return Failure{t.Name, unfinished}
	case t.Error == "":
		return Failure{t.Name, "(no output)"}
	}
	return Failure{t.Name, t.Error}
}

// Render writes one section per combo: its failing tests with their first
// error line, then the ratchet's findings (REGRESSION, UNEXPECTED PASS, FLAKY).
func Render(w io.Writer, expectDir, resultsDir string, combos []string) error {
	return RenderExcluding(w, expectDir, "", resultsDir, combos)
}

// RenderExcluding is Render for a platform lane, whose expectations are expectDir's minus
// excludeDir's exclusions (ratchet.CheckDirExcluding).
func RenderExcluding(w io.Writer, expectDir, excludeDir, resultsDir string, combos []string) error {
	reports, err := ratchet.CheckDirExcluding(expectDir, excludeDir, resultsDir, combos)
	if err != nil {
		return err
	}
	for _, c := range combos {
		fmt.Fprintf(w, "### %s\n\n", c)
		tests, ok, err := outcome.ReadResults(resultsDir, c)
		if err != nil {
			return err
		} else if !ok {
			fmt.Fprintln(w, "no results (the matrix job did not produce them)")
			fmt.Fprintln(w)
		} else {
			fails := outcome.Failed(tests)
			fmt.Fprintf(w, "%d failing test(s)\n\n", len(fails))
			for _, t := range fails {
				f := failure(t)
				fmt.Fprintf(w, "- `%s`: %s\n", f.Test, f.Error)
			}
			if len(fails) > 0 {
				fmt.Fprintln(w)
			}
		}
		findings := reports[c].Findings(c)
		for _, line := range findings {
			fmt.Fprintf(w, "- %s\n", line)
		}
		if len(findings) > 0 {
			fmt.Fprintln(w)
		}
	}
	return nil
}
