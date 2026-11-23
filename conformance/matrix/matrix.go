// Package matrix runs the conformance suite across the four
// {go,rust} client x {go,rust} server combinations.
package matrix

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
)

// Combo is one client/server pairing. Impl values are "go" or "rust".
type Combo struct{ Client, Server string }

// Name is written client-server, e.g. "rust-go" is a Rust client against a Go server.
func (c Combo) Name() string { return c.Client + "-" + c.Server }

// Combos returns the four combinations in a stable order.
func Combos() []Combo {
	return []Combo{{"go", "go"}, {"rust", "go"}, {"go", "rust"}, {"rust", "rust"}}
}

// Bins holds the path to each implementation's binary. Rust may be empty or
// point at a file that does not exist yet.
type Bins struct{ Go, Rust string }

// ErrTestsFailed is what a Runner returns when the suite ran but some tests failed.
var ErrTestsFailed = errors.New("tests failed")

// Runner runs the suite with the given environment and returns `go test -json` output.
// It returns ErrTestsFailed (or wraps it) when the suite ran with failures.
type Runner func(env []string) ([]byte, error)

// Config configures Run.
type Config struct {
	Bins   Bins
	OutDir string
	Runner Runner
}

// Result is the outcome of one combo.
type Result struct {
	Combo  Combo
	File   string
	Passed bool
}

// Run runs every combo and writes OutDir/<combo>.json. Test failures are
// recorded in the results, not returned as errors.
func Run(cfg Config) ([]Result, error) {
	if err := os.MkdirAll(cfg.OutDir, 0o755); err != nil {
		return nil, err
	}
	var results []Result
	for _, c := range Combos() {
		env := append(cleanEnv(os.Environ()),
			"CHISEL_CLIENT_BIN="+cfg.binFor(c.Client),
			"CHISEL_SERVER_BIN="+cfg.binFor(c.Server),
		)
		out, err := cfg.Runner(env)
		passed := err == nil
		if err != nil && !errors.Is(err, ErrTestsFailed) {
			return results, err
		}
		file := filepath.Join(cfg.OutDir, c.Name()+".json")
		if werr := os.WriteFile(file, out, 0o644); werr != nil {
			return results, werr
		}
		results = append(results, Result{Combo: c, File: file, Passed: passed})
	}
	return results, nil
}

// cleanEnv drops any ambient CHISEL_CLIENT_BIN/CHISEL_SERVER_BIN so only the
// matrix's own values reach the child.
func cleanEnv(env []string) []string {
	var out []string
	for _, kv := range env {
		if strings.HasPrefix(kv, "CHISEL_CLIENT_BIN=") || strings.HasPrefix(kv, "CHISEL_SERVER_BIN=") {
			continue
		}
		out = append(out, kv)
	}
	return out
}

// binFor resolves an implementation to a binary path. A missing Rust binary
// maps to a path that does not exist, so the harness fails every test rather
// than silently falling back to Go.
func (c Config) binFor(impl string) string {
	p := c.Bins.Go
	if impl == "rust" {
		p = c.Bins.Rust
		if _, err := os.Stat(p); p == "" || err != nil {
			return filepath.Join(c.OutDir, "missing-rust-binary")
		}
	}
	return p
}

// RustBinary returns the release binary built from rust/ under root, if present.
func RustBinary(root string) (string, bool) {
	p := filepath.Join(root, "rust", "target", "release", "chisel")
	if st, err := os.Stat(p); err == nil && !st.IsDir() {
		return p, true
	}
	return "", false
}
