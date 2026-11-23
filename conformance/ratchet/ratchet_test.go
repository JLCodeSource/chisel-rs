package ratchet_test

import (
	"slices"
	"testing"

	"github.com/jpillora/chisel/conformance/ratchet"
)

func TestParseExpectationsSkipsCommentsAndBlanks(t *testing.T) {
	got := ratchet.ParseExpectations([]byte("# header\nTestA\n\n  TestB  # trailing\r\nTestA\n"))
	if want := []string{"TestA", "TestB"}; !slices.Equal(got, want) {
		t.Fatalf("got %v, want %v", got, want)
	}
}

const sample = `{"Action":"run","Test":"TestA"}
{"Action":"pass","Test":"TestA/sub"}
{"Action":"pass","Test":"TestA"}
{"Action":"run","Test":"TestB"}
{"Action":"fail","Test":"TestB"}
{"Action":"skip","Test":"TestC"}
{"Action":"pass","Test":"TestD"}
not json at all
{"Action":"pass","Package":"p"}
`

func TestPassedIsTopLevelPassesOnly(t *testing.T) {
	got := ratchet.Passed([]byte(sample))
	if want := []string{"TestA", "TestD"}; !slices.Equal(got, want) {
		t.Fatalf("got %v, want %v", got, want)
	}
}

func TestCheckRegression(t *testing.T) {
	r := ratchet.Check([]string{"TestA", "TestB"}, []string{"TestA"})
	if r.OK() || !slices.Equal(r.Regressions, []string{"TestB"}) || len(r.Unexpected) != 0 {
		t.Fatalf("got %+v", r)
	}
}

func TestCheckUnexpectedPass(t *testing.T) {
	r := ratchet.Check([]string{"TestA"}, []string{"TestA", "TestZ"})
	if r.OK() || !slices.Equal(r.Unexpected, []string{"TestZ"}) || len(r.Regressions) != 0 {
		t.Fatalf("got %+v", r)
	}
}

func TestCheckExactMatchAndEmptyAreOK(t *testing.T) {
	if r := ratchet.Check([]string{"TestA"}, []string{"TestA"}); !r.OK() {
		t.Fatalf("exact: %+v", r)
	}
	if r := ratchet.Check(nil, nil); !r.OK() {
		t.Fatalf("empty: %+v", r)
	}
}
