package main

import (
	"math"
	"testing"
)

func near(a, b float64) bool { return math.Abs(a-b) < 1e-9 }

func TestMedian(t *testing.T) {
	cases := []struct {
		in   []float64
		want float64
	}{
		{[]float64{3}, 3},
		{[]float64{5, 1, 3}, 3},
		{[]float64{4, 1, 3, 2}, 2.5},
	}
	for _, c := range cases {
		if got := Median(c.in); !near(got, c.want) {
			t.Errorf("Median(%v) = %v, want %v", c.in, got, c.want)
		}
	}
}

func TestMedianDoesNotMutateInput(t *testing.T) {
	in := []float64{3, 1, 2}
	Median(in)
	if in[0] != 3 || in[1] != 1 || in[2] != 2 {
		t.Fatalf("input reordered: %v", in)
	}
}

func TestPercentileInterpolates(t *testing.T) {
	xs := make([]float64, 0, 101)
	for i := 0; i <= 100; i++ {
		xs = append(xs, float64(i))
	}
	if got := Percentile(xs, 95); !near(got, 95) {
		t.Errorf("p95 = %v, want 95", got)
	}
	if got := Percentile([]float64{10, 20}, 95); !near(got, 19.5) {
		t.Errorf("p95 of two = %v, want 19.5", got)
	}
	if got := Percentile([]float64{7}, 95); !near(got, 7) {
		t.Errorf("p95 of one = %v, want 7", got)
	}
}

func TestEmptyIsNaN(t *testing.T) {
	if !math.IsNaN(Median(nil)) || !math.IsNaN(Percentile(nil, 95)) {
		t.Fatal("empty input must give NaN")
	}
}

func TestSummarize(t *testing.T) {
	s := Summarize([]float64{1, 2, 3, 4, 5})
	if s.N != 5 || !near(s.Median, 3) || !near(s.Min, 1) || !near(s.Max, 5) || !near(s.P95, 4.8) {
		t.Fatalf("unexpected summary %+v", s)
	}
}

func TestRatio(t *testing.T) {
	if got, ok := Ratio(2, 4); !ok || !near(got, 0.5) {
		t.Errorf("Ratio(2,4) = %v,%v", got, ok)
	}
	if _, ok := Ratio(2, 0); ok {
		t.Error("Ratio with zero denominator must be undefined")
	}
	if _, ok := Ratio(math.NaN(), 1); ok {
		t.Error("Ratio with NaN must be undefined")
	}
}
