// Package ratchet compares `go test -json` output against an expectations file.
package ratchet

// Report is the outcome of comparing results with expectations.
type Report struct {
	Regressions []string // expected to pass, did not
	Unexpected  []string // passed, not listed in expectations
}

// OK reports whether the ratchet holds.
func (r Report) OK() bool { return len(r.Regressions) == 0 && len(r.Unexpected) == 0 }

// ParseExpectations parses an expectations file: one test name per line,
// blank lines and #-comments ignored.
func ParseExpectations(data []byte) []string { return nil }

// Passed returns the sorted names of top-level tests that passed in `go test -json` output.
func Passed(jsonOut []byte) []string { return nil }

// Check compares the expected list with the tests that passed.
func Check(expected, passed []string) Report { return Report{} }
