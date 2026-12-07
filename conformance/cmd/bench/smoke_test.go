package main

import (
	"io"
	"math"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/jpillora/chisel/conformance/harness"
	"github.com/jpillora/chisel/conformance/matrix"
)

// rustBin returns the Rust chisel if one is available, else "".
func rustBin() string {
	if p := os.Getenv("CHISEL_RUST_BIN"); p != "" {
		return p
	}
	root, err := filepath.Abs("../../..")
	if err != nil {
		return ""
	}
	p, _ := matrix.RustBinary(root)
	return p
}

// TestSmokeQuick runs the harness in quick mode and checks the report shape.
// It asserts nothing about absolute speed.
func TestSmokeQuick(t *testing.T) {
	if testing.Short() {
		t.Skip("short")
	}
	bins := map[string]string{"go": harness.ServerBin(t)}
	if r := rustBin(); r != "" {
		bins["rust"] = r
	}
	rep, err := Run(QuickConfig(), bins, AllCombos(), io.Discard)
	if err != nil {
		t.Fatal(err)
	}
	if len(rep.Errors) > 0 {
		t.Fatalf("trials failed: %+v", rep.Errors)
	}
	wantCombos := 1
	if len(bins) == 2 {
		wantCombos = 4
	}
	names := map[string]bool{}
	for _, m := range rep.Metrics {
		names[m.Name] = true
		if len(m.Combos) != wantCombos {
			t.Errorf("%s has %d combos, want %d", m.Name, len(m.Combos), wantCombos)
		}
		for c, s := range m.Combos {
			if s.N != 1 || math.IsNaN(s.Median) || s.Median <= 0 {
				t.Errorf("%s/%s implausible summary %+v", m.Name, c, s)
			}
		}
	}
	for _, want := range []string{"connect_ms", "tunnel_ready_ms", "latency_median_ms", "latency_p95_ms",
		"throughput_1MB_MBps", "stdio_1MB_MBps", "concurrent_total_ms",
		"server_cpu_s", "client_cpu_s", "server_rss_mb", "client_rss_mb"} {
		if !names[want] {
			t.Errorf("metric %s missing", want)
		}
	}
	if !strings.Contains(rep.Markdown(), "go-go") {
		t.Error("markdown lacks go-go column")
	}
	if _, err := rep.JSON(); err != nil {
		t.Error(err)
	}
}
