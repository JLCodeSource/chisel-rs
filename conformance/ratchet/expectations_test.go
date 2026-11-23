package ratchet_test

import (
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"testing"

	"github.com/jpillora/chisel/conformance/matrix"
	"github.com/jpillora/chisel/conformance/ratchet"
)

func TestEveryComboHasAnExpectationsFile(t *testing.T) {
	for _, c := range matrix.Combos() {
		if _, err := os.Stat(filepath.Join("..", "expectations", c.Name()+".txt")); err != nil {
			t.Errorf("%s: %v", c.Name(), err)
		}
	}
}

// go-go is the reference: it must list every test in the suite.
func TestGoGoExpectsEveryTest(t *testing.T) {
	re := regexp.MustCompile(`(?m)^func (Test\w+)\(t \*testing\.T\)`)
	files, _ := filepath.Glob(filepath.Join("..", "*_test.go"))
	var all []string
	for _, f := range files {
		b, err := os.ReadFile(f)
		if err != nil {
			t.Fatal(err)
		}
		for _, m := range re.FindAllSubmatch(b, -1) {
			all = append(all, string(m[1]))
		}
	}
	slices.Sort(all)
	data, err := os.ReadFile(filepath.Join("..", "expectations", "go-go.txt"))
	if err != nil {
		t.Fatal(err)
	}
	if got := ratchet.ParseExpectations(data); !slices.Equal(got, all) {
		t.Fatalf("go-go.txt = %v\nwant every test = %v", got, all)
	}
}
