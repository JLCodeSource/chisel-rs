package ccrypto

// Windows-semantics checks that also run on Linux: they pin the two causes of
// the Windows CI failures in fixtures_test.go (pf-310).

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// The test binary must carry the platform's executable suffix, otherwise
// exec cannot run it on Windows.
func TestBinNameExeSuffix(t *testing.T) {
	for goos, want := range map[string]string{
		"windows": "chisel.exe",
		"linux":   "chisel",
		"darwin":  "chisel",
	} {
		if got := binName(goos); got != want {
			t.Errorf("binName(%q) = %q, want %q", goos, got, want)
		}
	}
}

// Fixtures, and the key files their generator reads, are byte-compared, so git
// must never convert their line endings (Windows runners default to
// core.autocrlf=true).
func TestFixturesPinnedToLF(t *testing.T) {
	b, err := os.ReadFile(filepath.Join("..", "..", "..", "..", ".gitattributes"))
	if err != nil {
		t.Fatalf("no .gitattributes: %v", err)
	}
	pinned := map[string]bool{}
	for _, l := range strings.Split(string(b), "\n") {
		f := strings.Fields(l)
		if len(f) >= 3 && f[1] == "text" && f[2] == "eol=lf" {
			pinned[f[0]] = true
		}
	}
	for _, pattern := range []string{"fixtures/**", "upstream/chisel/share/ccrypto/testdata/**"} {
		if !pinned[pattern] {
			t.Errorf(".gitattributes lacks `%s text eol=lf`", pattern)
		}
	}
}

// Windows has no Unix permission bits (files report 0666), so the file-mode
// assertion only applies elsewhere.
func TestModeCheckApplies(t *testing.T) {
	for goos, want := range map[string]bool{"windows": false, "linux": true, "darwin": true} {
		if got := modeCheckApplies(goos); got != want {
			t.Errorf("modeCheckApplies(%q) = %v, want %v", goos, got, want)
		}
	}
}
