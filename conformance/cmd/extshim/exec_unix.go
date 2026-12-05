//go:build !windows

package main

import (
	"os"
	"syscall"
)

// run replaces this process with target, so it only returns on failure.
func run(target string, args []string) (int, error) {
	return 0, syscall.Exec(target, append([]string{target}, args...), os.Environ())
}
