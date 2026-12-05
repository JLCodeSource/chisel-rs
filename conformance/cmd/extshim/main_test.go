package main

import (
	"slices"
	"testing"
)

// Decision 0005 §5: the shim adds --extended right after the subcommand, and leaves
// everything else as the test wrote it.
func TestWithExtendedFollowsTheSubcommand(t *testing.T) {
	for _, c := range []struct{ in, want []string }{
		{[]string{"server", "--port", "1"}, []string{"server", "--extended", "--port", "1"}},
		{[]string{"client", "-v", "127.0.0.1:1", "3000"}, []string{"client", "--extended", "-v", "127.0.0.1:1", "3000"}},
		{[]string{"server", "--help"}, []string{"server", "--extended", "--help"}},
		{[]string{"--version"}, []string{"--version"}},
		{[]string{"--help"}, []string{"--help"}},
		{[]string{"bogus", "server"}, []string{"bogus", "server"}},
		{[]string{}, []string{}},
	} {
		if got := withExtended(c.in); !slices.Equal(got, c.want) {
			t.Errorf("withExtended(%q) = %q, want %q", c.in, got, c.want)
		}
	}
}
