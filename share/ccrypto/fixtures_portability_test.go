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

// Fixtures are byte-compared, so git must never convert their line endings
// (Windows runners default to core.autocrlf=true).
func TestFixturesPinnedToLF(t *testing.T) {
	b, err := os.ReadFile(filepath.Join("..", "..", ".gitattributes"))
	if err != nil {
		t.Fatalf("no .gitattributes: %v", err)
	}
	for _, l := range strings.Split(string(b), "\n") {
		f := strings.Fields(l)
		if len(f) >= 3 && f[0] == "fixtures/**" && f[1] == "text" && f[2] == "eol=lf" {
			return
		}
	}
	t.Fatal(".gitattributes lacks `fixtures/** text eol=lf`")
}

// binName is the file name for the built chisel binary on goos.
func binName(goos string) string {
	if goos == "windows" {
		return "chisel.exe"
	}
	return "chisel"
}
