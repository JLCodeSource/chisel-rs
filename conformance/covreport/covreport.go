// Package covreport turns `go tool covdata` output into a coverage gap report.
package covreport

import (
	"fmt"
	"os"
	"os/exec"
	"path"
	"path/filepath"
	"slices"
	"sort"
	"strconv"
	"strings"
)

const modPath = "github.com/jpillora/chisel"

// userFacing are the packages whose behaviour a user can observe from the CLI.
var userFacing = []string{
	modPath,
	modPath + "/client",
	modPath + "/server",
	modPath + "/share/tunnel",
	modPath + "/share/settings",
}

// PkgCov is one package's statement coverage.
type PkgCov struct {
	Pkg     string
	Percent float64
}

// FuncCov is one function's coverage.
type FuncCov struct {
	Pkg, File string
	Line      int
	Name      string
	Percent   float64
}

// FuncReport is the parsed `covdata func` output.
type FuncReport struct {
	Funcs []FuncCov
	Total float64
}

func parsePercent(s string) (float64, error) {
	return strconv.ParseFloat(strings.TrimSuffix(s, "%"), 64)
}

// ParsePercent parses `go tool covdata percent` output.
func ParsePercent(out string) ([]PkgCov, error) {
	var res []PkgCov
	for _, line := range strings.Split(out, "\n") {
		f := strings.Fields(line)
		if len(f) == 0 {
			continue
		}
		// <pkg> coverage: <pct>% of statements
		if len(f) != 5 || f[1] != "coverage:" {
			return nil, fmt.Errorf("unrecognised percent line %q", line)
		}
		p, err := parsePercent(f[2])
		if err != nil {
			return nil, fmt.Errorf("bad percent in %q: %w", line, err)
		}
		res = append(res, PkgCov{Pkg: f[0], Percent: p})
	}
	return res, nil
}

// ParseFunc parses `go tool covdata func` output.
func ParseFunc(out string) (FuncReport, error) {
	var res FuncReport
	for _, line := range strings.Split(out, "\n") {
		f := strings.Fields(line)
		if len(f) == 0 {
			continue
		}
		if len(f) != 3 {
			return res, fmt.Errorf("unrecognised func line %q", line)
		}
		p, err := parsePercent(f[2])
		if err != nil {
			return res, fmt.Errorf("bad percent in %q: %w", line, err)
		}
		if f[0] == "total" {
			res.Total = p
			continue
		}
		// <import path>/<file>.go:<line>:
		loc := strings.TrimSuffix(f[0], ":")
		i := strings.LastIndex(loc, ":")
		if i < 0 {
			return res, fmt.Errorf("bad location in %q", line)
		}
		n, err := strconv.Atoi(loc[i+1:])
		if err != nil {
			return res, fmt.Errorf("bad line number in %q: %w", line, err)
		}
		file := loc[:i]
		res.Funcs = append(res.Funcs, FuncCov{
			Pkg: path.Dir(file), File: path.Base(file), Line: n, Name: f[1], Percent: p,
		})
	}
	return res, nil
}

// UserFacing reports whether pkg is one of the user-facing packages.
func UserFacing(pkg string) bool {
	return slices.Contains(userFacing, pkg)
}

// MissingPackages lists user-facing packages absent from pkgs, which means
// coverage collection failed (for example an empty GOCOVERDIR).
func MissingPackages(pkgs []PkgCov) []string {
	have := map[string]bool{}
	for _, p := range pkgs {
		have[p.Pkg] = true
	}
	var missing []string
	for _, p := range userFacing {
		if !have[p] {
			missing = append(missing, p)
		}
	}
	sort.Strings(missing)
	return missing
}

// Report renders the markdown gap report: per-package coverage, then every
// never-executed function in the user-facing packages.
func Report(pkgs []PkgCov, fr FuncReport) string {
	var b strings.Builder
	b.WriteString("# Go coverage report\n\n")
	b.WriteString("Go chisel built with `go build -cover`, driven by the conformance suite (go-go combo).\n\n")
	fmt.Fprintf(&b, "Total statement coverage: **%.1f%%**\n\n", fr.Total)
	b.WriteString("## Per package\n\n| Package | Coverage | User-facing |\n|---|---|---|\n")
	for _, p := range pkgs {
		uf := ""
		if UserFacing(p.Pkg) {
			uf = "yes"
		}
		fmt.Fprintf(&b, "| `%s` | %.1f%% | %s |\n", p.Pkg, p.Percent, uf)
	}
	b.WriteString("\n## Uncovered functions in user-facing packages\n\nFunctions never executed (0.0%) by the suite.\n")
	for _, pkg := range userFacing {
		var gaps []FuncCov
		for _, f := range fr.Funcs {
			if f.Pkg == pkg && f.Percent == 0 {
				gaps = append(gaps, f)
			}
		}
		if len(gaps) == 0 {
			continue
		}
		fmt.Fprintf(&b, "\n### `%s`\n\n", pkg)
		for _, f := range gaps {
			fmt.Fprintf(&b, "- `%s:%d` `%s`\n", f.File, f.Line, f.Name)
		}
	}
	return b.String()
}

// GoToolCovdata runs `go tool covdata <args>` and returns its stdout; it is
// the production runner for Generate.
func GoToolCovdata(args ...string) (string, error) {
	out, err := exec.Command("go", append([]string{"tool", "covdata"}, args...)...).Output()
	return string(out), err
}

// Generate writes report.md, percent.txt, func.txt and coverage.out into outDir from the
// covdata directory covDir. run invokes `go tool covdata <args>` and returns
// its stdout.
func Generate(covDir, outDir string, run func(args ...string) (string, error)) error {
	in := "-i=" + covDir
	pctOut, err := run("percent", in)
	if err != nil {
		return fmt.Errorf("covdata percent: %w", err)
	}
	funcOut, err := run("func", in)
	if err != nil {
		return fmt.Errorf("covdata func: %w", err)
	}
	pkgs, err := ParsePercent(pctOut)
	if err != nil {
		return err
	}
	if missing := MissingPackages(pkgs); len(missing) > 0 {
		return fmt.Errorf("no coverage data for user-facing packages: %s", strings.Join(missing, ", "))
	}
	fr, err := ParseFunc(funcOut)
	if err != nil {
		return err
	}
	if err := os.MkdirAll(outDir, 0o755); err != nil {
		return err
	}
	// coverage.out feeds `go tool cover -html`.
	if _, err := run("textfmt", in, "-o="+filepath.Join(outDir, "coverage.out")); err != nil {
		return fmt.Errorf("covdata textfmt: %w", err)
	}
	for name, content := range map[string]string{
		"percent.txt": pctOut,
		"func.txt":    funcOut,
		"report.md":   Report(pkgs, fr),
	} {
		if err := os.WriteFile(filepath.Join(outDir, name), []byte(content), 0o644); err != nil {
			return err
		}
	}
	return nil
}
