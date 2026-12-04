package main

import (
	"errors"
	"fmt"
	"io"
	"strings"
	"testing"
)

func fakeTrial(failCombo string, failIter int) TrialFunc {
	return func(tr Trial) (map[string]float64, error) {
		vals := map[string]float64{"connect_ms": 1}
		if tr.Combo.Name() == failCombo && tr.Iteration == failIter {
			// partial values are kept, the failing metric is named.
			return vals, &StageError{Metric: "throughput_10MB_MBps", Err: errors.New("unexpected EOF")}
		}
		vals["latency_median_ms"] = 2
		return vals, nil
	}
}

func testCfg(n int) Config {
	return Config{Iterations: n, Sizes: []int{10 * mb}}
}

func TestRunScheduleContinuesAfterFailure(t *testing.T) {
	rep := runSchedule(testCfg(3), AllCombos(), fakeTrial("go-rust", 1), io.Discard)
	if len(rep.Errors) != 1 {
		t.Fatalf("got %d errors, want 1: %+v", len(rep.Errors), rep.Errors)
	}
	e := rep.Errors[0]
	if e.Combo != "go-rust" || e.Iteration != 2 || e.Metric != "throughput_10MB_MBps" || !strings.Contains(e.Error, "unexpected EOF") {
		t.Errorf("unexpected error record %+v", e)
	}
	if rep.ErrorCounts["go-rust"] != 1 || len(rep.ErrorCounts) != 1 {
		t.Errorf("error counts %v", rep.ErrorCounts)
	}
	byName := map[string]MetricReport{}
	for _, m := range rep.Metrics {
		byName[m.Name] = m
	}
	if got := byName["latency_median_ms"].Combos["go-rust"].N; got != 2 {
		t.Errorf("failed trial contributed a full sample set: N=%d, want 2", got)
	}
	if got := byName["connect_ms"].Combos["go-rust"].N; got != 3 {
		t.Errorf("partial values of the failed trial are dropped: N=%d, want 3", got)
	}
	if got := byName["connect_ms"].Combos["go-go"].N; got != 3 {
		t.Errorf("other combos lost trials: N=%d", got)
	}
}

func TestRunScheduleWithoutFailures(t *testing.T) {
	rep := runSchedule(testCfg(2), AllCombos(), fakeTrial("", 0), io.Discard)
	if len(rep.Errors) != 0 || len(rep.ErrorCounts) != 0 {
		t.Fatalf("unexpected errors %+v", rep.Errors)
	}
}

func TestPlainErrorHasNoMetric(t *testing.T) {
	fn := func(Trial) (map[string]float64, error) { return nil, fmt.Errorf("start server: boom") }
	rep := runSchedule(testCfg(1), []Combo{{Client: "go", Server: "go"}}, fn, io.Discard)
	if len(rep.Errors) != 1 || rep.Errors[0].Metric != "" || rep.Errors[0].Error != "start server: boom" {
		t.Fatalf("got %+v", rep.Errors)
	}
}

func TestErrorsInReports(t *testing.T) {
	rep := runSchedule(testCfg(2), AllCombos(), fakeTrial("go-rust", 0), io.Discard)
	md := rep.Markdown()
	for _, want := range []string{"Failed trials", "go-rust", "unexpected EOF", "throughput_10MB_MBps"} {
		if !strings.Contains(md, want) {
			t.Errorf("markdown lacks %q:\n%s", want, md)
		}
	}
	b, err := rep.JSON()
	if err != nil || !strings.Contains(string(b), `"error_counts"`) || !strings.Contains(string(b), `"errors"`) {
		t.Fatalf("json lacks errors: %v\n%s", err, b)
	}
	clean := runSchedule(testCfg(1), AllCombos(), fakeTrial("", 0), io.Discard)
	if strings.Contains(clean.Markdown(), "Failed trials") {
		t.Error("clean run must not mention failures")
	}
}

func TestStageErrorMessage(t *testing.T) {
	var err error = &StageError{Metric: "m", Err: errors.New("x")}
	if err.Error() != "m: x" || !errors.Is(err, err) {
		t.Fatalf("got %q", err.Error())
	}
}
