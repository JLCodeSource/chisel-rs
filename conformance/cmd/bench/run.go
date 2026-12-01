package main

import (
	"fmt"
	"io"
	"runtime"
	"time"
)

const (
	kb = 1000
	mb = 1000 * kb
)

// Config sizes a benchmark run.
type Config struct {
	Iterations  int
	Quick       bool
	LatencyReqs int           // sequential small requests per trial
	Sizes       []int         // bulk transfer sizes in bytes
	Concurrency int           // simultaneous tunnelled connections
	ConcBytes   int           // bytes per concurrent connection
	Budget      time.Duration // stop starting new rounds after this; 0 = none
}

// DefaultConfig is what CI runs.
func DefaultConfig() Config {
	return Config{Iterations: 7, LatencyReqs: 500, Sizes: []int{1 * mb, 10 * mb, 100 * mb},
		Concurrency: 50, ConcBytes: 100 * kb, Budget: 8 * time.Minute}
}

// QuickConfig is a local smoke run.
func QuickConfig() Config {
	return Config{Iterations: 1, Quick: true, LatencyReqs: 30, Sizes: []int{1 * mb},
		Concurrency: 8, ConcBytes: 10 * kb}
}

// Metrics lists the metrics a trial produces for cfg, in report order.
func Metrics(cfg Config) []MetricDef {
	defs := []MetricDef{
		{Name: "connect_ms", Unit: "ms"},
		{Name: "latency_median_ms", Unit: "ms"},
		{Name: "latency_p95_ms", Unit: "ms"},
	}
	for _, s := range cfg.Sizes {
		defs = append(defs, MetricDef{Name: fmt.Sprintf("throughput_%dMB_MBps", s/mb), Unit: "MB/s", HigherBetter: true})
	}
	return append(defs,
		MetricDef{Name: "concurrent_total_ms", Unit: "ms"},
		MetricDef{Name: "server_cpu_s", Unit: "s"},
		MetricDef{Name: "client_cpu_s", Unit: "s"},
		MetricDef{Name: "server_rss_mb", Unit: "MB"},
		MetricDef{Name: "client_rss_mb", Unit: "MB"},
	)
}

// Run executes the ABAB schedule for every combo whose binaries exist in bins
// (keys "go" and "rust") and reports the results.
func Run(cfg Config, bins map[string]string, log io.Writer) (Report, error) {
	var combos []Combo
	for _, c := range AllCombos() {
		if bins[c.Client] != "" && bins[c.Server] != "" {
			combos = append(combos, c)
		}
	}
	if len(combos) == 0 {
		return Report{}, fmt.Errorf("no binaries given")
	}
	var samples []Sample
	start := time.Now()
	done := 0 // completed rounds
	trials := Schedule(combos, cfg.Iterations)
	for i, tr := range trials {
		roundStart := i%len(combos) == 0
		if roundStart && done > 0 && cfg.Budget > 0 && time.Since(start) > cfg.Budget {
			fmt.Fprintf(log, "budget %s exhausted after %d iteration(s)\n", cfg.Budget, done)
			break
		}
		fmt.Fprintf(log, "[%d/%d] iteration %d: %s\n", i+1, len(trials), tr.Iteration+1, tr.Combo.Name())
		vals, err := runTrial(cfg, bins[tr.Combo.Client], bins[tr.Combo.Server])
		if err != nil {
			return Report{}, fmt.Errorf("%s: %w", tr.Combo.Name(), err)
		}
		for k, v := range vals {
			samples = append(samples, Sample{tr.Combo.Name(), k, v})
		}
		if (i+1)%len(combos) == 0 {
			done++
		}
	}
	meta := Meta{Time: time.Now().UTC().Format(time.RFC3339), Iterations: done, Quick: cfg.Quick,
		NumCPU: runtime.NumCPU(), GOOS: runtime.GOOS, GOARCH: runtime.GOARCH, Versions: map[string]string{}}
	for k, b := range bins {
		if b != "" {
			meta.Versions[k] = version(b)
		}
	}
	return BuildReport(meta, Metrics(cfg), samples), nil
}
