package main

import (
	"os"
	"os/exec"
	"path/filepath"
	"testing"

	"github.com/jpillora/chisel/conformance/covreport"
)

// A conformance test that exercises a Go function must show it covered, or the gap report
// lies. TestStdioRemote drives Proxy.runStdio, so an instrumented run of that one test must
// give it a non-zero count (crs-i0t): the stdio client's counters have to reach GOCOVERDIR.
func TestStdioRemoteCountsRunStdio(t *testing.T) {
	if testing.Short() {
		t.Skip("builds an instrumented chisel and runs a conformance test")
	}
	tmp := t.TempDir()
	bin := filepath.Join(tmp, "chisel")
	covDir := filepath.Join(tmp, "covdata")
	if err := os.Mkdir(covDir, 0o755); err != nil {
		t.Fatal(err)
	}

	build := exec.Command("go", "build", "-cover", "-coverpkg=./...", "-o", bin, ".")
	build.Dir = "../../../upstream/chisel"
	if out, err := build.CombinedOutput(); err != nil {
		t.Fatalf("build: %v\n%s", err, out)
	}
	test := exec.Command("go", "test", "-count=1", "-run", "^TestStdioRemote$", ".")
	test.Dir = "../.."
	test.Env = append(os.Environ(), "GOCOVERDIR="+covDir, "CHISEL_SERVER_BIN="+bin, "CHISEL_CLIENT_BIN="+bin)
	if out, err := test.CombinedOutput(); err != nil {
		t.Fatalf("TestStdioRemote: %v\n%s", err, out)
	}

	out, err := covreport.GoToolCovdata("func", "-i="+covDir)
	if err != nil {
		t.Fatalf("covdata func: %v", err)
	}
	fr, err := covreport.ParseFunc(out)
	if err != nil {
		t.Fatal(err)
	}
	for _, f := range fr.Funcs {
		if f.Name == "*Proxy.runStdio" {
			if f.Percent == 0 {
				t.Fatalf("%s/%s:%d %s is at 0%% although TestStdioRemote ran it: the stdio client's counters were lost", f.Pkg, f.File, f.Line, f.Name)
			}
			return
		}
	}
	t.Fatal("covdata func lists no *Proxy.runStdio")
}
