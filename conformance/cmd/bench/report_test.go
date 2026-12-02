package main

import (
	"encoding/json"
	"strings"
	"testing"
)

func sampleReport() Report {
	defs := []MetricDef{
		{Name: "connect_ms", Unit: "ms"},
		{Name: "throughput_1MB_MBps", Unit: "MB/s", HigherBetter: true},
	}
	var s []Sample
	for _, v := range []float64{10, 12, 14} {
		s = append(s, Sample{"go-go", "connect_ms", v}, Sample{"rust-rust", "connect_ms", v * 2})
	}
	for _, v := range []float64{100, 110} {
		s = append(s, Sample{"go-go", "throughput_1MB_MBps", v}, Sample{"rust-rust", "throughput_1MB_MBps", v / 2})
	}
	return BuildReport(Meta{Iterations: 3, Quick: true}, defs, s)
}

func TestBuildReportSummariesAndRatios(t *testing.T) {
	r := sampleReport()
	m := r.Metrics[0]
	if m.Name != "connect_ms" {
		t.Fatalf("metric order not preserved: %s", m.Name)
	}
	if got := m.Combos["go-go"].Median; got != 12 {
		t.Errorf("go-go median %v", got)
	}
	if got := m.Ratios["rust-rust"]; got != 2 {
		t.Errorf("ratio %v, want 2", got)
	}
	if _, ok := m.Ratios["go-go"]; ok {
		t.Error("baseline has no ratio")
	}
}

func TestJSONRoundTrip(t *testing.T) {
	b, err := sampleReport().JSON()
	if err != nil {
		t.Fatal(err)
	}
	var back Report
	if err := json.Unmarshal(b, &back); err != nil {
		t.Fatal(err)
	}
	if len(back.Metrics) != 2 || back.Metrics[1].Combos["rust-rust"].N != 2 {
		t.Fatalf("round trip lost data: %+v", back)
	}
}

func TestMarkdownTable(t *testing.T) {
	md := sampleReport().Markdown()
	for _, want := range []string{"| Metric |", "go-go", "rust-rust", "connect_ms", "2.00x", "p95"} {
		if !strings.Contains(md, want) {
			t.Errorf("markdown lacks %q:\n%s", want, md)
		}
	}
	if strings.Contains(md, "rust-go") {
		t.Errorf("combos without samples must not get columns:\n%s", md)
	}
}

func TestRegressionsAreDirectionAware(t *testing.T) {
	r := sampleReport()
	regs := r.Regressions(0.25)
	if len(regs) != 2 {
		t.Fatalf("got %+v, want both metrics flagged", regs)
	}
	// connect_ms is 2x slower (ratio 2); throughput halved (ratio 0.5).
	if len(r.Regressions(1.5)) != 0 {
		t.Error("a 150% threshold should flag nothing")
	}
	better := BuildReport(Meta{}, []MetricDef{{Name: "x", Unit: "ms"}},
		[]Sample{{"go-go", "x", 10}, {"rust-rust", "x", 5}})
	if len(better.Regressions(0.1)) != 0 {
		t.Error("an improvement must not be a regression")
	}
}

func TestMarkdownShowsSpreadOfGoClientAgainstRustServer(t *testing.T) {
	defs := []MetricDef{{Name: "throughput_100MB_MBps", Unit: "MB/s", HigherBetter: true}}
	var s []Sample
	for _, v := range []float64{400, 400, 400} {
		s = append(s, Sample{"go-go", "throughput_100MB_MBps", v})
	}
	for _, v := range []float64{320, 360, 380} {
		s = append(s, Sample{"go-rust", "throughput_100MB_MBps", v})
	}
	md := BuildReport(Meta{Iterations: 3}, defs, s).Markdown()
	for _, want := range []string{"go-rust / go-go", "0.90 (0.80-0.95)"} {
		if !strings.Contains(md, want) {
			t.Errorf("markdown lacks %q:\n%s", want, md)
		}
	}
}
