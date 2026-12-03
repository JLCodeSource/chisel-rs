//go:build !windows

package main

import (
	"os"
	"runtime"
	"syscall"
)

// usage returns an exited process's CPU seconds (user plus system) and peak RSS in MB.
func usage(ps *os.ProcessState) (cpu, rss float64) {
	ru, ok := ps.SysUsage().(*syscall.Rusage)
	if !ok {
		return 0, 0
	}
	cpu = float64(ru.Utime.Nano()+ru.Stime.Nano()) / 1e9
	rss = float64(ru.Maxrss) / 1024 // KB on linux
	if runtime.GOOS == "darwin" {
		rss = float64(ru.Maxrss) / (1024 * 1024) // bytes
	}
	return cpu, rss
}
