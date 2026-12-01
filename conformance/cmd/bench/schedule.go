package main

// Combo is a client implementation talking to a server implementation.
type Combo struct{ Client, Server string }

// Name is "client-server", matching the conformance matrix naming.
func (c Combo) Name() string { return c.Client + "-" + c.Server }

// AllCombos lists the four combos, baseline (go-go) first.
func AllCombos() []Combo {
	return []Combo{{"go", "go"}, {"rust", "go"}, {"go", "rust"}, {"rust", "rust"}}
}

// Trial is one scheduled run of a combo.
type Trial struct {
	Iteration int
	Combo     Combo
}

// Schedule interleaves the combos round by round (ABAB...) so slow drift on
// the machine hits every combo alike. The starting combo rotates each round to
// cancel position bias, and no combo runs twice in a row (for 2+ combos).
func Schedule(combos []Combo, iterations int) []Trial {
	var out []Trial
	n := len(combos)
	for it := 0; it < iterations; it++ {
		for i := 0; i < n; i++ {
			out = append(out, Trial{Iteration: it, Combo: combos[(i+it)%n]})
		}
	}
	return out
}
