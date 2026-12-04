package main

import (
	"fmt"
	"strings"
)

// Combo is a client implementation talking to a server implementation,
// directly or (Hops > 0) through a chain of that many hops.
type Combo struct {
	Client, Server string
	Hops           int
}

// Name is "client-server", matching the conformance matrix naming, with
// "-<n>hop" for a chain.
func (c Combo) Name() string {
	if c.Hops > 0 {
		return fmt.Sprintf("%s-%s-%dhop", c.Client, c.Server, c.Hops)
	}
	return c.Client + "-" + c.Server
}

// ChainCombos is impl talking to impl over each of the given hop counts.
func ChainCombos(impl string, hops []int) []Combo {
	var out []Combo
	for _, h := range hops {
		out = append(out, Combo{Client: impl, Server: impl, Hops: h})
	}
	return out
}

// AllCombos lists the four combos, baseline (go-go) first.
func AllCombos() []Combo {
	return []Combo{
		{Client: "go", Server: "go"}, {Client: "rust", Server: "go"},
		{Client: "go", Server: "rust"}, {Client: "rust", Server: "rust"},
	}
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

// ParseCombos parses a comma-separated list of combo names such as
// "go-rust,rust-go"; empty means all four.
func ParseCombos(s string) ([]Combo, error) {
	if strings.TrimSpace(s) == "" {
		return AllCombos(), nil
	}
	var out []Combo
	for _, name := range strings.Split(s, ",") {
		name = strings.TrimSpace(name)
		found := false
		for _, c := range AllCombos() {
			if c.Name() == name {
				out, found = append(out, c), true
			}
		}
		if !found {
			return nil, fmt.Errorf("unknown combo %q", name)
		}
	}
	return out, nil
}
