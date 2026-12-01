// Command matrix builds both implementations and runs the conformance suite
// for the four client x server combos, writing go test -json output to
// conformance/results/<combo>.json.
//
// Exit status is non-zero only if go-go (the reference) fails or the matrix
// itself cannot run (set CHISEL_GO_BIN / CHISEL_RUST_BIN to skip the build); failures in Rust combos are expected until the port lands.
package main

import (
	"bytes"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"

	"github.com/jpillora/chisel/conformance/matrix"
)

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, "matrix:", err)
		os.Exit(1)
	}
}

func run() error {
	confDir, err := os.Getwd()
	if err != nil {
		return err
	}
	root := filepath.Dir(confDir)
	tmp, err := os.MkdirTemp("", "chisel-matrix-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(tmp)

	bins, ok := matrix.PrebuiltBins(os.Getenv)
	if !ok {
		var err error
		if bins, err = build(root, tmp); err != nil {
			return err
		}
	}
	combos, err := matrix.SelectCombos(os.Getenv("COMBO"))
	if err != nil {
		return err
	}
	lane := matrix.LaneFor(os.Getenv)
	results, err := matrix.Run(matrix.Config{
		Combos: combos,
		Bins:   bins,
		OutDir: filepath.Join(confDir, lane.ResultsDir),
		Runner: goTestRunner(confDir, lane),
	})
	if err != nil {
		return err
	}
	return report(results)
}

// build compiles Go chisel into tmp and (incrementally) the Rust release
// binary. A failed or absent Rust build yields an empty path, which makes every
// Rust combo fail rather than crash the matrix.
func build(root, tmp string) (matrix.Bins, error) {
	goBin := filepath.Join(tmp, "chisel-go")
	if err := runIn(filepath.Join(root, "upstream", "chisel"), "go", "build", "-o", goBin, "."); err != nil {
		return matrix.Bins{}, fmt.Errorf("building Go chisel: %w", err)
	}
	if _, err := os.Stat(filepath.Join(root, "rust", "Cargo.toml")); err != nil {
		fmt.Fprintln(os.Stderr, "matrix: rust/ not present, Rust combos will fail")
	} else if err := runIn(filepath.Join(root, "rust"), "cargo", "build", "--release"); err != nil {
		fmt.Fprintln(os.Stderr, "matrix: cargo build failed, treating Rust binary as missing:", err)
	}
	rustBin, _ := matrix.RustBinary(root)
	return matrix.Bins{Go: goBin, Rust: rustBin}, nil
}

// goTestRunner runs the lane's tests (see matrix.LaneFor) once per call.
func goTestRunner(confDir string, lane matrix.Lane) matrix.Runner {
	return func(env []string) ([]byte, error) {
		cmd := exec.Command("go", lane.Args()...)
		cmd.Dir = confDir
		cmd.Env = append(env, lane.Env...)
		var out bytes.Buffer
		cmd.Stdout = &out
		cmd.Stderr = os.Stderr
		err := cmd.Run()
		var ee *exec.ExitError
		if errors.As(err, &ee) {
			return out.Bytes(), matrix.ErrTestsFailed
		}
		return out.Bytes(), err
	}
}

func runIn(dir, name string, args ...string) error {
	cmd := exec.Command(name, args...)
	cmd.Dir = dir
	cmd.Stdout, cmd.Stderr = os.Stderr, os.Stderr
	return cmd.Run()
}

// report prints one line per combo and fails only if the go-go reference failed.
func report(results []matrix.Result) error {
	var refFailed bool
	for _, r := range results {
		status := "FAIL"
		if r.Passed {
			status = "ok"
		}
		fmt.Printf("%-10s %-4s %s\n", r.Combo.Name(), status, r.File)
		refFailed = refFailed || (r.Combo == matrix.Combos()[0] && !r.Passed)
	}
	if refFailed {
		return errors.New("go-go (reference) failed")
	}
	return nil
}
