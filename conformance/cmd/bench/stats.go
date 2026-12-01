package main

import (
	"math"
	"sort"
)

// Summary is the distribution of one metric for one combo.
type Summary struct {
	N      int     `json:"n"`
	Median float64 `json:"median"`
	P95    float64 `json:"p95"`
	Min    float64 `json:"min"`
	Max    float64 `json:"max"`
}

// Percentile returns the p-th percentile (0-100) by linear interpolation
// between closest ranks. It does not modify xs. Empty input gives NaN.
func Percentile(xs []float64, p float64) float64 {
	if len(xs) == 0 {
		return math.NaN()
	}
	s := append([]float64(nil), xs...)
	sort.Float64s(s)
	rank := p / 100 * float64(len(s)-1)
	lo := int(math.Floor(rank))
	hi := int(math.Ceil(rank))
	return s[lo] + (s[hi]-s[lo])*(rank-float64(lo))
}

// Median is the 50th percentile.
func Median(xs []float64) float64 { return Percentile(xs, 50) }

// Summarize computes the Summary of xs.
func Summarize(xs []float64) Summary {
	return Summary{
		N:      len(xs),
		Median: Median(xs),
		P95:    Percentile(xs, 95),
		Min:    Percentile(xs, 0),
		Max:    Percentile(xs, 100),
	}
}

// Ratio is num/den; ok is false when it is undefined (zero or NaN input).
func Ratio(num, den float64) (float64, bool) {
	if den == 0 || math.IsNaN(num) || math.IsNaN(den) || math.IsInf(num, 0) || math.IsInf(den, 0) {
		return 0, false
	}
	return num / den, true
}
