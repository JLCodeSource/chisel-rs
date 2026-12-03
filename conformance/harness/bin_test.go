package harness

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// On windows-latest the checkout has CRLF line endings (core.autocrlf), so go.mod starts
// "module github.com/jpillora/chisel\r\n"; the Go module must still be found (crs-82p).
func TestGoModuleDirAcceptsCRLFGoMod(t *testing.T) {
	root := t.TempDir()
	mod := filepath.Join(root, "upstream", "chisel")
	if err := os.MkdirAll(mod, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(mod, "go.mod"), []byte("module github.com/jpillora/chisel\r\n\r\ngo 1.26.0\r\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	t.Chdir(filepath.Join(root))
	got, err := goModuleDir()
	if err != nil {
		t.Fatal(err)
	}
	if want, _ := filepath.EvalSymlinks(mod); !sameDir(t, got, want) {
		t.Fatalf("goModuleDir = %q, want %q", got, mod)
	}
}

// A Go binary built by the harness must be runnable: on Windows that means a .exe name.
func TestExeNameHasThePlatformSuffix(t *testing.T) {
	name := exeName("chisel-stamped")
	if strings.HasSuffix(name, ".exe") != (exeSuffix == ".exe") || !strings.HasPrefix(name, "chisel-stamped") {
		t.Fatalf("exeName = %q", name)
	}
}

func sameDir(t *testing.T, a, b string) bool {
	t.Helper()
	ra, _ := filepath.EvalSymlinks(a)
	rb, _ := filepath.EvalSymlinks(b)
	return ra == rb
}
