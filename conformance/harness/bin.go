package harness

import (
	"bytes"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"testing"
	"time"
)

var buildOnce sync.Once
var builtBin string
var buildErr error

// ServerBin resolves CHISEL_SERVER_BIN or builds the Go chisel from upstream/chisel.
func ServerBin(t testing.TB) string { t.Helper(); return resolve(t, "CHISEL_SERVER_BIN") }

// ClientBin resolves CHISEL_CLIENT_BIN or builds the Go chisel from upstream/chisel.
func ClientBin(t testing.TB) string { t.Helper(); return resolve(t, "CHISEL_CLIENT_BIN") }

func resolve(t testing.TB, env string) string {
	t.Helper()
	if p := os.Getenv(env); p != "" {
		return p
	}
	buildOnce.Do(func() { builtBin, buildErr = buildGo() })
	if buildErr != nil {
		t.Fatalf("%s unset and building Go chisel failed: %v", env, buildErr)
	}
	return builtBin
}

// BuildGoStamped builds the Go chisel from upstream/chisel with its build
// version stamped (-X share.BuildVersion=version), for observing behaviour
// that dev builds (0.0.0*) deliberately suppress. The result is always the Go
// implementation, whatever CHISEL_*_BIN says.
func BuildGoStamped(t testing.TB, version string) string {
	t.Helper()
	modDir, err := goModuleDir()
	if err != nil {
		t.Fatal(err)
	}
	out := filepath.Join(t.TempDir(), exeName("chisel-stamped"))
	if err := goBuild(modDir, out, "-ldflags", "-X github.com/jpillora/chisel/share.BuildVersion="+version); err != nil {
		t.Fatalf("stamped build: %v", err)
	}
	// The first launch of a freshly built executable belongs to the build, not
	// to the test: on Windows the antivirus scans a new .exe when it first runs,
	// and on a hosted runner that has taken over the 10s a test gives a
	// `--version` run (crs-7z5d). The workflow does the same for the binaries it
	// builds. Checking the output also proves the stamp took.
	if got := strings.TrimSpace(Run(t, Cmd{Bin: out, Args: []string{"--version"}}, firstRunTimeout).Stdout); got != version {
		t.Fatalf("stamped build reports version %q, want %q", got, version)
	}
	return out
}

// firstRunTimeout bounds a new binary's first launch, scan included: a
// build-sized budget, not a run-sized one.
const firstRunTimeout = 2 * time.Minute

// goModuleDir finds the Go chisel module (upstream/chisel in the repo modDir) by
// walking up from the working directory.
func goModuleDir() (string, error) {
	dir, err := os.Getwd()
	if err != nil {
		return "", err
	}
	for {
		mod := filepath.Join(dir, "upstream", "chisel")
		// The first line, without a CR: a Windows checkout may have CRLF line endings.
		if b, err := os.ReadFile(filepath.Join(mod, "go.mod")); err == nil {
			first, _, _ := bytes.Cut(b, []byte("\n"))
			if string(bytes.TrimSuffix(first, []byte("\r"))) == "module github.com/jpillora/chisel" {
				return mod, nil
			}
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return "", errors.New("upstream/chisel Go module not found")
		}
		dir = parent
	}
}

func buildGo() (string, error) {
	modDir, err := goModuleDir()
	if err != nil {
		return "", err
	}
	dir, err := os.MkdirTemp("", "chisel-conformance-")
	if err != nil {
		return "", err
	}
	out := filepath.Join(dir, exeName("chisel"))
	if err := goBuild(modDir, out); err != nil {
		return "", err
	}
	return out, nil
}

// goBuild runs `go build <flags> -o out .` in dir, folding the compiler output
// into the error.
func goBuild(dir, out string, flags ...string) error {
	cmd := exec.Command("go", append(append([]string{"build"}, flags...), "-o", out, ".")...)
	cmd.Dir = dir
	if b, err := cmd.CombinedOutput(); err != nil {
		return fmt.Errorf("%v\n%s", err, b)
	}
	return nil
}

// exeSuffix is what a runnable binary's name needs on this platform: ".exe" on Windows.
var exeSuffix = func() string {
	if runtime.GOOS == "windows" {
		return ".exe"
	}
	return ""
}()

// exeName is name with the platform's executable suffix.
func exeName(name string) string { return name + exeSuffix }
