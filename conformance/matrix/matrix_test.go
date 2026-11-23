package matrix_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/jpillora/chisel/conformance/matrix"
)

func names(cs []matrix.Combo) []string {
	var out []string
	for _, c := range cs {
		out = append(out, c.Name())
	}
	return out
}

func TestCombosAreClientServer(t *testing.T) {
	got := names(matrix.Combos())
	want := []string{"go-go", "rust-go", "go-rust", "rust-rust"}
	if !slices.Equal(got, want) {
		t.Fatalf("combos = %v, want %v", got, want)
	}
}

func envOf(env []string, key string) string {
	for _, kv := range env {
		if v, ok := strings.CutPrefix(kv, key+"="); ok {
			return v
		}
	}
	return ""
}

// fakeRunner records the env of each invocation and returns canned output.
type fakeRunner struct{ envs [][]string }

func (f *fakeRunner) run(env []string) ([]byte, error) {
	f.envs = append(f.envs, env)
	return []byte(`{"Action":"pass"}` + "\n"), nil
}

func TestRunWritesFourResultFilesWiringBins(t *testing.T) {
	dir := t.TempDir()
	goBin := filepath.Join(dir, "chisel-go")
	rustBin := filepath.Join(dir, "chisel-rust")
	for _, p := range []string{goBin, rustBin} {
		if err := os.WriteFile(p, []byte("x"), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	out := filepath.Join(dir, "results")
	fr := &fakeRunner{}
	res, err := matrix.Run(matrix.Config{Bins: matrix.Bins{Go: goBin, Rust: rustBin}, OutDir: out, Runner: fr.run})
	if err != nil {
		t.Fatal(err)
	}
	if len(res) != 4 || len(fr.envs) != 4 {
		t.Fatalf("results=%d runs=%d, want 4", len(res), len(fr.envs))
	}
	for i, c := range matrix.Combos() {
		if _, err := os.Stat(filepath.Join(out, c.Name()+".json")); err != nil {
			t.Errorf("missing result file for %s: %v", c.Name(), err)
		}
		env := fr.envs[i]
		bin := map[string]string{"go": goBin, "rust": rustBin}
		if got := envOf(env, "CHISEL_CLIENT_BIN"); got != bin[c.Client] {
			t.Errorf("%s client bin = %q", c.Name(), got)
		}
		if got := envOf(env, "CHISEL_SERVER_BIN"); got != bin[c.Server] {
			t.Errorf("%s server bin = %q", c.Name(), got)
		}
	}
}

func TestMissingRustBinaryDoesNotCrashAndPointsAtNonexistentPath(t *testing.T) {
	dir := t.TempDir()
	goBin := filepath.Join(dir, "chisel-go")
	if err := os.WriteFile(goBin, []byte("x"), 0o755); err != nil {
		t.Fatal(err)
	}
	fr := &fakeRunner{}
	res, err := matrix.Run(matrix.Config{Bins: matrix.Bins{Go: goBin, Rust: filepath.Join(dir, "nope")}, OutDir: dir, Runner: fr.run})
	if err != nil {
		t.Fatal(err)
	}
	if len(res) != 4 {
		t.Fatalf("results = %d, want 4", len(res))
	}
	for i, c := range matrix.Combos() {
		for _, k := range []string{"CHISEL_CLIENT_BIN", "CHISEL_SERVER_BIN"} {
			v := envOf(fr.envs[i], k)
			if v == "" {
				t.Fatalf("%s: %s unset (must be set so the harness doesn't fall back to Go)", c.Name(), k)
			}
			if c.Client == "rust" && k == "CHISEL_CLIENT_BIN" || c.Server == "rust" && k == "CHISEL_SERVER_BIN" {
				if _, err := os.Stat(v); err == nil {
					t.Errorf("%s: %s=%q exists, want nonexistent", c.Name(), k, v)
				}
			}
		}
	}
}

func TestFailingRunIsRecordedNotFatal(t *testing.T) {
	dir := t.TempDir()
	runner := func(env []string) ([]byte, error) {
		return []byte(`{"Action":"fail"}` + "\n"), matrix.ErrTestsFailed
	}
	res, err := matrix.Run(matrix.Config{Bins: matrix.Bins{Go: "g", Rust: ""}, OutDir: dir, Runner: runner})
	if err != nil {
		t.Fatalf("test failures must not be an error: %v", err)
	}
	for _, r := range res {
		if r.Passed {
			t.Errorf("%s marked passed", r.Combo.Name())
		}
		if b, _ := os.ReadFile(r.File); !strings.Contains(string(b), "fail") {
			t.Errorf("%s: output not saved", r.Combo.Name())
		}
	}
}

func TestRustBinaryDiscovery(t *testing.T) {
	root := t.TempDir()
	if p, ok := matrix.RustBinary(root); ok {
		t.Fatalf("found %q in empty tree", p)
	}
	bin := filepath.Join(root, "rust", "target", "release", "chisel")
	if err := os.MkdirAll(filepath.Dir(bin), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(bin, []byte("x"), 0o755); err != nil {
		t.Fatal(err)
	}
	if p, ok := matrix.RustBinary(root); !ok || p != bin {
		t.Fatalf("RustBinary = %q, %v; want %q", p, ok, bin)
	}
}

// Ambient CHISEL_*_BIN from the caller's shell must not leak into the combos:
// each child env carries exactly one value per key, the matrix's own.
func TestRunDoesNotLeakAmbientBinEnv(t *testing.T) {
	dir := t.TempDir()
	ambient := filepath.Join(dir, "ambient")
	if err := os.WriteFile(ambient, []byte("x"), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("CHISEL_CLIENT_BIN", ambient)
	t.Setenv("CHISEL_SERVER_BIN", ambient)
	fr := &fakeRunner{}
	if _, err := matrix.Run(matrix.Config{Bins: matrix.Bins{Go: "g", Rust: filepath.Join(dir, "nope")}, OutDir: dir, Runner: fr.run}); err != nil {
		t.Fatal(err)
	}
	for i, c := range matrix.Combos() {
		for _, k := range []string{"CHISEL_CLIENT_BIN", "CHISEL_SERVER_BIN"} {
			n := 0
			for _, kv := range fr.envs[i] {
				if strings.HasPrefix(kv, k+"=") {
					n++
				}
			}
			if n != 1 {
				t.Errorf("%s: %s appears %d times in child env, want 1", c.Name(), k, n)
			}
			if got := envOf(fr.envs[i], k); got == ambient {
				t.Errorf("%s: %s leaked ambient value", c.Name(), k)
			}
		}
	}
}
