package main

import (
	"io"
	"math"
	"strings"
	"testing"

	"github.com/jpillora/chisel/conformance/harness"
)

// Each hop count is a variant of one combo, named after it.
func TestChainCombosNameEachHopCount(t *testing.T) {
	var names []string
	for _, c := range ChainCombos("rust", []int{1, 2, 3}) {
		names = append(names, c.Name())
	}
	if got := strings.Join(names, ","); got != "rust-rust-1hop,rust-rust-2hop,rust-rust-3hop" {
		t.Fatalf("names = %s", got)
	}
	if got := (Combo{Client: "go", Server: "rust"}).Name(); got != "go-rust" {
		t.Errorf("a plain combo is still named %q, want go-rust", got)
	}
}

// A chain trial reports set-up, latency, throughput, concurrency and the CPU of
// every chisel process in the chain; no stdio or per-process RSS.
func TestChainMetrics(t *testing.T) {
	var names []string
	for _, d := range ChainMetrics(DefaultConfig()) {
		names = append(names, d.Name)
	}
	want := "connect_ms,tunnel_ready_ms,latency_median_ms,latency_p95_ms," +
		"throughput_1MB_MBps,throughput_10MB_MBps,throughput_100MB_MBps,concurrent_total_ms,total_cpu_s"
	if got := strings.Join(names, ","); got != want {
		t.Fatalf("metrics = %s\nwant      %s", got, want)
	}
}

// Chain ratios are within the run, against one hop, for every longer chain.
func TestChainReportRatiosAreAgainstOneHop(t *testing.T) {
	defs := []MetricDef{{Name: "latency_median_ms", Unit: "ms"}}
	var s []Sample
	for _, v := range []float64{1, 1.2, 0.8} {
		s = append(s,
			Sample{"rust-rust-1hop", "latency_median_ms", v},
			Sample{"rust-rust-2hop", "latency_median_ms", 2 * v},
			Sample{"rust-rust-3hop", "latency_median_ms", 3 * v})
	}
	r := BuildChainReport(Meta{Iterations: 3}, defs, s)
	m := r.Metrics[0]
	if m.Ratios["rust-rust-2hop"] != 2 || m.Ratios["rust-rust-3hop"] != 3 {
		t.Fatalf("ratios = %v, want 2hop 2 and 3hop 3 against 1hop", m.Ratios)
	}
	md := r.Markdown()
	for _, want := range []string{"rust-rust-1hop", "rust-rust-3hop", "2.00x", "3.00x"} {
		if !strings.Contains(md, want) {
			t.Errorf("markdown lacks %q:\n%s", want, md)
		}
	}
	if strings.Contains(md, "Rust/Go") {
		t.Errorf("a chain report has no Rust/Go column:\n%s", md)
	}
}

// RunChain over one, two and three hops: every metric has a value for every
// hop count, and longer chains have their ratio against one hop. It asserts
// nothing about absolute speed.
func TestSmokeChainQuick(t *testing.T) {
	if testing.Short() {
		t.Skip("short")
	}
	impl, bin := "go", harness.ServerBin(t)
	if r := rustBin(); r != "" {
		impl, bin = "rust", r
	}
	rep, err := RunChain(QuickConfig(), impl, bin, []int{1, 2, 3}, io.Discard)
	if err != nil {
		t.Fatal(err)
	}
	if len(rep.Errors) > 0 {
		t.Fatalf("trials failed: %+v", rep.Errors)
	}
	for _, m := range rep.Metrics {
		if len(m.Combos) != 3 {
			t.Errorf("%s has %d hop counts, want 3", m.Name, len(m.Combos))
		}
		for c, s := range m.Combos {
			if s.N != 1 || math.IsNaN(s.Median) || s.Median <= 0 {
				t.Errorf("%s/%s implausible summary %+v", m.Name, c, s)
			}
		}
		for _, hops := range []string{"2hop", "3hop"} {
			if _, ok := m.Ratios[impl+"-"+impl+"-"+hops]; !ok {
				t.Errorf("%s has no %s ratio: %v", m.Name, hops, m.Ratios)
			}
		}
	}
}

// -chain takes a comma-separated list of distinct positive hop counts, one of
// them 1 (the baseline every ratio is against).
func TestParseHops(t *testing.T) {
	got, err := ParseHops(" 1, 2,3 ")
	if err != nil || len(got) != 3 || got[0] != 1 || got[1] != 2 || got[2] != 3 {
		t.Fatalf("ParseHops = %v, %v; want [1 2 3]", got, err)
	}
	for _, bad := range []string{"", "2,3", "1,x", "1,0", "1,-2", "1,2,2"} {
		if hops, err := ParseHops(bad); err == nil {
			t.Errorf("ParseHops(%q) = %v, want an error", bad, hops)
		}
	}
}
