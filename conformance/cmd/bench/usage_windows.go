//go:build windows

package main

import "os"

// usage returns an exited process's CPU seconds (user plus system). Windows reports no peak RSS
// through os.ProcessState, so rss is 0; the benchmark runs on Linux only (bench.yml).
func usage(ps *os.ProcessState) (cpu, rss float64) {
	return (ps.UserTime() + ps.SystemTime()).Seconds(), 0
}
