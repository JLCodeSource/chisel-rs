package main

import (
	"encoding/json"
	"fmt"
	"sort"
	"strings"
)

// Baseline is the combo every ratio is relative to.
const Baseline = "go-go"

// Headline is the combo whose ratio is the Rust/Go figure.
const Headline = "rust-rust"

// MetricDef describes a metric.
type MetricDef struct {
	Name         string `json:"name"`
	Unit         string `json:"unit"`
	HigherBetter bool   `json:"higher_better"`
}

// Sample is one trial's value of one metric.
type Sample struct {
	Combo, Metric string
	Value         float64
}

// Meta describes the run.
type Meta struct {
	Time       string            `json:"time,omitempty"`
	Iterations int               `json:"iterations"`
	Quick      bool              `json:"quick"`
	NumCPU     int               `json:"num_cpu,omitempty"`
	GOOS       string            `json:"goos,omitempty"`
	GOARCH     string            `json:"goarch,omitempty"`
	Versions   map[string]string `json:"versions,omitempty"`
}

// MetricReport is one metric across combos.
type MetricReport struct {
	MetricDef
	Combos map[string]Summary `json:"combos"`
	// Ratios are combo median / go-go median, for every non-baseline combo.
	Ratios map[string]float64 `json:"ratios,omitempty"`
}

// Report is the full benchmark result.
type Report struct {
	Meta Meta `json:"meta"`
	// Baseline is the combo the ratios are against: go-go, or the one-hop
	// variant in a chain report.
	Baseline string         `json:"baseline"`
	Metrics  []MetricReport `json:"metrics"`
	// Errors lists failed trials; ErrorCounts counts them per combo.
	Errors      []TrialError   `json:"errors,omitempty"`
	ErrorCounts map[string]int `json:"error_counts,omitempty"`
}

// TrialError records one failed trial. Iteration is 1-based; Metric is the
// workload that failed, empty for setup failures.
type TrialError struct {
	Combo     string `json:"combo"`
	Iteration int    `json:"iteration"`
	Metric    string `json:"metric,omitempty"`
	Error     string `json:"error"`
}

// WithErrors attaches failed trials and their per-combo counts.
func (r Report) WithErrors(errs []TrialError) Report {
	r.Errors = errs
	for _, e := range errs {
		if r.ErrorCounts == nil {
			r.ErrorCounts = map[string]int{}
		}
		r.ErrorCounts[e.Combo]++
	}
	return r
}

// Regression is a metric where the headline combo is worse than baseline by
// more than a threshold.
type Regression struct {
	Metric string  `json:"metric"`
	Combo  string  `json:"combo"`
	Ratio  float64 `json:"ratio"`
}

// BuildReport summarises samples per metric and combo, in defs order, with
// ratios against go-go.
func BuildReport(meta Meta, defs []MetricDef, samples []Sample) Report {
	return buildReport(meta, defs, samples, Baseline)
}

// BuildChainReport is BuildReport for a chain run: ratios are against the
// one-hop variant.
func BuildChainReport(meta Meta, defs []MetricDef, samples []Sample) Report {
	baseline := ""
	for _, s := range samples {
		if strings.HasSuffix(s.Combo, "-1hop") {
			baseline = s.Combo
		}
	}
	return buildReport(meta, defs, samples, baseline)
}

func buildReport(meta Meta, defs []MetricDef, samples []Sample, baseline string) Report {
	r := Report{Meta: meta, Baseline: baseline}
	for _, d := range defs {
		by := map[string][]float64{}
		for _, s := range samples {
			if s.Metric == d.Name {
				by[s.Combo] = append(by[s.Combo], s.Value)
			}
		}
		m := MetricReport{MetricDef: d, Combos: map[string]Summary{}}
		for c, xs := range by {
			m.Combos[c] = Summarize(xs)
		}
		if base, ok := m.Combos[baseline]; ok {
			for c, s := range m.Combos {
				if c == baseline {
					continue
				}
				if q, ok := Ratio(s.Median, base.Median); ok {
					if m.Ratios == nil {
						m.Ratios = map[string]float64{}
					}
					m.Ratios[c] = q
				}
			}
		}
		r.Metrics = append(r.Metrics, m)
	}
	return r
}

// JSON renders the report.
func (r Report) JSON() ([]byte, error) { return json.MarshalIndent(r, "", "  ") }

// combos returns the combo names present, in canonical order.
func (r Report) combos() []string {
	seen := map[string]bool{}
	for _, m := range r.Metrics {
		for c := range m.Combos {
			seen[c] = true
		}
	}
	var out []string
	for _, c := range AllCombos() {
		if seen[c.Name()] {
			out = append(out, c.Name())
			delete(seen, c.Name())
		}
	}
	var rest []string
	for c := range seen {
		rest = append(rest, c)
	}
	sort.Strings(rest)
	return append(out, rest...)
}

// ratioColumn is a ratio column of the markdown table: combo's median over
// the baseline's, under label.
type ratioColumn struct{ combo, label string }

// chain reports whether r is a chain report (ratios against one hop).
func (r Report) chain() bool { return r.Baseline != Baseline }

// ratioColumns is Rust/Go for a combo report; for a chain report, every
// longer chain against one hop.
func (r Report) ratioColumns(cs []string) []ratioColumn {
	if !r.chain() {
		return []ratioColumn{{Headline, "Rust/Go"}}
	}
	hop := func(c string) string { return c[strings.LastIndex(c, "-")+1:] }
	var out []ratioColumn
	for _, c := range cs {
		if c != r.Baseline {
			out = append(out, ratioColumn{c, hop(c) + " / " + hop(r.Baseline)})
		}
	}
	return out
}

// Markdown renders a table: median (p95) per combo and the ratio columns.
func (r Report) Markdown() string {
	cs := r.combos()
	cols := r.ratioColumns(cs)
	var b strings.Builder
	if r.chain() {
		fmt.Fprintf(&b, "### chisel chain overhead\n\n")
		fmt.Fprintf(&b, "%d iteration(s), quick=%v. Cells are median (p95); each ratio is that chain's median / the %s median (lower is better except throughput).\n\n",
			r.Meta.Iterations, r.Meta.Quick, r.Baseline)
	} else {
		fmt.Fprintf(&b, "### chisel benchmark: Rust vs Go\n\n")
		fmt.Fprintf(&b, "%d iteration(s), quick=%v. Cells are median (p95); ratio is %s / %s median (lower is better except throughput).\n\n",
			r.Meta.Iterations, r.Meta.Quick, Headline, Baseline)
	}
	b.WriteString("| Metric | Unit |")
	for _, c := range cs {
		b.WriteString(" " + c + " |")
	}
	for _, col := range cols {
		b.WriteString(" " + col.label + " |")
	}
	b.WriteString("\n|---|---|")
	for range len(cs) + len(cols) {
		b.WriteString("---:|")
	}
	b.WriteString("\n")
	for _, m := range r.Metrics {
		fmt.Fprintf(&b, "| %s | %s |", m.Name, m.Unit)
		for _, c := range cs {
			if s, ok := m.Combos[c]; ok {
				fmt.Fprintf(&b, " %s (%s) |", num(s.Median), num(s.P95))
			} else {
				b.WriteString(" - |")
			}
		}
		for _, col := range cols {
			if q, ok := m.Ratios[col.combo]; ok {
				fmt.Fprintf(&b, " %.2fx |", q)
			} else {
				b.WriteString(" - |")
			}
		}
		b.WriteString("\n")
	}
	b.WriteString(r.spreadMarkdown())
	if len(r.Errors) > 0 {
		b.WriteString("\n**Failed trials** (their completed metrics are kept; the rest are missing from the medians):\n\n")
		b.WriteString("| Combo | Iteration | Metric | Error |\n|---|---:|---|---|\n")
		for _, e := range r.Errors {
			fmt.Fprintf(&b, "| %s | %d | %s | %s |\n", e.Combo, e.Iteration, e.Metric, e.Error)
		}
	}
	return b.String()
}

// spreadMarkdown tabulates the Go client against the Rust server: the go-rust median over the
// go-go median, with the range from go-rust's min and max over the same median, so a ratio
// comes with the run-to-run noise it has to be read against. Empty without both combos.
func (r Report) spreadMarkdown() string {
	var b strings.Builder
	for _, m := range r.Metrics {
		base, ok1 := m.Combos[Baseline]
		gr, ok2 := m.Combos["go-rust"]
		if !ok1 || !ok2 {
			continue
		}
		mid, ok := Ratio(gr.Median, base.Median)
		lo, ok3 := Ratio(gr.Min, base.Median)
		hi, ok4 := Ratio(gr.Max, base.Median)
		if !ok || !ok3 || !ok4 {
			continue
		}
		if b.Len() == 0 {
			b.WriteString("\n**go-rust / go-go** (median ratio, range of go-rust min-max over the go-go median):\n\n| Metric | Ratio |\n|---|---:|\n")
		}
		fmt.Fprintf(&b, "| %s | %.2f (%.2f-%.2f) |\n", m.Name, mid, lo, hi)
	}
	return b.String()
}

func num(v float64) string {
	switch {
	case v >= 100:
		return fmt.Sprintf("%.0f", v)
	case v >= 10:
		return fmt.Sprintf("%.1f", v)
	default:
		return fmt.Sprintf("%.2f", v)
	}
}

// Regressions lists metrics where the headline combo is worse than the
// baseline by more than threshold (0.25 = 25%), taking direction into account.
func (r Report) Regressions(threshold float64) []Regression {
	var out []Regression
	for _, m := range r.Metrics {
		q, ok := m.Ratios[Headline]
		if !ok {
			continue
		}
		worse := q > 1+threshold
		if m.HigherBetter {
			worse = q < 1/(1+threshold)
		}
		if worse {
			out = append(out, Regression{Metric: m.Name, Combo: Headline, Ratio: q})
		}
	}
	return out
}
