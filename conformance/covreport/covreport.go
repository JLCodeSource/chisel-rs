// Package covreport turns `go tool covdata` output into a coverage gap report.
package covreport

import (
	"fmt"
	"os"
	"os/exec"
	"path"
	"path/filepath"
	"regexp"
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

// importFile is the import path of f's source file, as profiles name it.
func (f FuncCov) importFile() string { return f.Pkg + "/" + f.File }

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

// Block is one basic block of a text coverage profile (`covdata textfmt`): File is
// the import path of its source file.
type Block struct {
	File               string
	StartLine, EndLine int
	Stmts              int
	Executed           bool
}

// ParseProfile parses a text coverage profile. A block listed more than once (one
// line per counter set) counts as executed if any of its lines has a count.
func ParseProfile(out string) ([]Block, error) {
	var res []Block
	index := map[string]int{}
	for _, line := range strings.Split(out, "\n") {
		if line == "" || strings.HasPrefix(line, "mode:") {
			continue
		}
		// <file>:<l0>.<c0>,<l1>.<c1> <stmts> <count>
		var b Block
		var c0, c1, count int
		pos, rest, ok := strings.Cut(line, " ")
		i := strings.LastIndex(pos, ":")
		if !ok || i < 0 {
			return nil, fmt.Errorf("unrecognised profile line %q", line)
		}
		if _, err := fmt.Sscanf(pos[i+1:]+" "+rest, "%d.%d,%d.%d %d %d", &b.StartLine, &c0, &b.EndLine, &c1, &b.Stmts, &count); err != nil {
			return nil, fmt.Errorf("unrecognised profile line %q: %w", line, err)
		}
		b.File, b.Executed = pos[:i], count > 0
		if j, seen := index[pos]; seen {
			res[j].Executed = res[j].Executed || b.Executed
			continue
		}
		index[pos] = len(res)
		res = append(res, b)
	}
	return res, nil
}

// LineRange is a run of never-executed source lines, how many statements it holds, and
// the B-items (docs/behaviour.md) whose Go source it overlaps.
type LineRange struct {
	Start, End, Stmts int
	Items             []string
}

// String is the range as a source reference: "41-43", or "50" for one line.
func (r LineRange) String() string {
	if r.Start == r.End {
		return strconv.Itoa(r.Start)
	}
	return fmt.Sprintf("%d-%d", r.Start, r.End)
}

// Cite is one Go source citation of a docs/behaviour.md item: lines Start-End of File,
// relative to upstream/chisel.
type Cite struct {
	ID, File   string
	Start, End int
}

// citeRe matches a citation such as main.go:45-48,104-114.
var citeRe = regexp.MustCompile(`([\w./-]+\.go):(\d+(?:-\d+)?(?:,\d+(?:-\d+)?)*)`)

// ParseBehaviour reads the Go source column of every B-item row of docs/behaviour.md;
// each table's header says which column that is.
func ParseBehaviour(md string) []Cite {
	var res []Cite
	col := 0 // the current table's Go source column; 0 means none
	for _, line := range strings.Split(md, "\n") {
		cells := strings.Split(line, "|")
		if len(cells) < 2 {
			continue
		}
		if strings.TrimSpace(cells[1]) == "ID" {
			col = slices.IndexFunc(cells, func(c string) bool { return strings.TrimSpace(c) == "Go source" })
			col = max(col, 0)
			continue
		}
		if col == 0 || col >= len(cells) || !strings.HasPrefix(strings.TrimSpace(cells[1]), "B-") {
			continue
		}
		id := strings.TrimSpace(cells[1])
		for _, m := range citeRe.FindAllStringSubmatch(cells[col], -1) {
			for _, r := range strings.Split(m[2], ",") {
				lo, hi, _ := strings.Cut(r, "-")
				start, _ := strconv.Atoi(lo)
				end := start
				if hi != "" {
					end, _ = strconv.Atoi(hi)
				}
				res = append(res, Cite{ID: id, File: m[1], Start: start, End: end})
			}
		}
	}
	return res
}

// items returns the IDs of the cites of file that overlap lines start-end, in order,
// each once.
func items(cites []Cite, file string, start, end int) []string {
	var ids []string
	for _, c := range cites {
		if c.File == file && c.Start <= end && start <= c.End && !slices.Contains(ids, c.ID) {
			ids = append(ids, c.ID)
		}
	}
	return ids
}

// FuncGap is a partially covered function and its never-executed lines.
type FuncGap struct {
	Func   FuncCov
	Ranges []LineRange
}

// Gaps returns the partially covered functions of the user-facing packages with their
// never-executed line ranges, in fr's order, each range with the B-items of cites it
// overlaps. A block belongs to the last function of its file that starts at or before it.
func Gaps(fr FuncReport, blocks []Block, cites []Cite) []FuncGap {
	byFile := map[string][]Block{}
	for _, b := range blocks {
		if !b.Executed {
			byFile[b.File] = append(byFile[b.File], b)
		}
	}
	starts := map[string][]int{} // function start lines per file, ascending
	for _, f := range fr.Funcs {
		starts[f.importFile()] = append(starts[f.importFile()], f.Line)
	}
	for _, s := range starts {
		sort.Ints(s)
	}
	var res []FuncGap
	for _, f := range fr.Funcs {
		if !UserFacing(f.Pkg) || f.Percent == 0 || f.Percent == 100 {
			continue
		}
		file := f.importFile()
		s := starts[file]
		next := s[sort.SearchInts(s, f.Line+1):]
		var mine []Block
		for _, b := range byFile[file] {
			if b.StartLine >= f.Line && (len(next) == 0 || b.StartLine < next[0]) {
				mine = append(mine, b)
			}
		}
		if len(mine) > 0 {
			ranges := mergeRanges(mine)
			rel := strings.TrimPrefix(strings.TrimPrefix(file, modPath), "/")
			for i := range ranges {
				ranges[i].Items = items(cites, rel, ranges[i].Start, ranges[i].End)
			}
			res = append(res, FuncGap{Func: f, Ranges: ranges})
		}
	}
	return res
}

// mergeRanges joins blocks whose lines touch or overlap into ranges, in line order.
func mergeRanges(blocks []Block) []LineRange {
	sort.Slice(blocks, func(i, j int) bool { return blocks[i].StartLine < blocks[j].StartLine })
	var res []LineRange
	for _, b := range blocks {
		if n := len(res); n > 0 && b.StartLine <= res[n-1].End {
			res[n-1].End = max(res[n-1].End, b.EndLine)
			res[n-1].Stmts += b.Stmts
			continue
		}
		res = append(res, LineRange{Start: b.StartLine, End: b.EndLine, Stmts: b.Stmts})
	}
	return res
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

// Report renders the markdown gap report: per-package coverage, every never-executed
// function in the user-facing packages, then the never-executed lines of their partially
// covered functions.
func Report(pkgs []PkgCov, fr FuncReport, gaps []FuncGap) string {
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
	var never []FuncCov
	for _, f := range fr.Funcs {
		if f.Percent == 0 {
			never = append(never, f)
		}
	}
	b.WriteString("\n## Uncovered functions in user-facing packages\n\nFunctions never executed (0.0%) by the suite.\n")
	perPackage(&b, never, func(f FuncCov) FuncCov { return f }, func(f FuncCov) string { return "" })
	b.WriteString("\n## Never-executed lines in partially covered functions\n\n" +
		"Functions the suite enters but does not run through, with their unexecuted lines.\n")
	perPackage(&b, gaps, func(g FuncGap) FuncCov { return g.Func }, func(g FuncGap) string {
		lines := make([]string, len(g.Ranges))
		for i, r := range g.Ranges {
			lines[i] = fmt.Sprintf("`%s:%s`", g.Func.File, r)
			if len(r.Items) > 0 {
				lines[i] += " (" + strings.Join(r.Items, ", ") + ")"
			}
		}
		return fmt.Sprintf(" (%.1f%%): %s", g.Func.Percent, strings.Join(lines, ", "))
	})
	return b.String()
}

// perPackage writes one `### <pkg>` list per user-facing package, in userFacing order:
// a line for each of items in that package, its function then detail(item).
func perPackage[T any](b *strings.Builder, items []T, fn func(T) FuncCov, detail func(T) string) {
	for _, pkg := range userFacing {
		header := false
		for _, it := range items {
			f := fn(it)
			if f.Pkg != pkg {
				continue
			}
			if !header {
				fmt.Fprintf(b, "\n### `%s`\n\n", pkg)
				header = true
			}
			fmt.Fprintf(b, "- `%s:%d` `%s`%s\n", f.File, f.Line, f.Name, detail(it))
		}
	}
}

// readCites parses the behaviour.md at path; "" yields none.
func readCites(path string) ([]Cite, error) {
	if path == "" {
		return nil, nil
	}
	md, err := os.ReadFile(path)
	return ParseBehaviour(string(md)), err
}

// GoToolCovdata runs `go tool covdata <args>` and returns its stdout; it is
// the production runner for Generate.
func GoToolCovdata(args ...string) (string, error) {
	out, err := exec.Command("go", append([]string{"tool", "covdata"}, args...)...).Output()
	return string(out), err
}

// Generate writes report.md, percent.txt, func.txt and coverage.out into outDir from the
// covdata directory covDir. behaviour is the path of docs/behaviour.md, whose Go source
// citations name the B-items a gap belongs to ("" maps no gaps). run invokes
// `go tool covdata <args>` and returns its stdout.
func Generate(covDir, outDir, behaviour string, run func(args ...string) (string, error)) error {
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
	// coverage.out feeds `go tool cover -html` and the line-level gaps.
	profile := filepath.Join(outDir, "coverage.out")
	if _, err := run("textfmt", in, "-o="+profile); err != nil {
		return fmt.Errorf("covdata textfmt: %w", err)
	}
	text, err := os.ReadFile(profile)
	if err != nil {
		return fmt.Errorf("covdata textfmt: %w", err)
	}
	blocks, err := ParseProfile(string(text))
	if err != nil {
		return err
	}
	cites, err := readCites(behaviour)
	if err != nil {
		return err
	}
	for name, content := range map[string]string{
		"percent.txt": pctOut,
		"func.txt":    funcOut,
		"report.md":   Report(pkgs, fr, Gaps(fr, blocks, cites)),
	} {
		if err := os.WriteFile(filepath.Join(outDir, name), []byte(content), 0o644); err != nil {
			return err
		}
	}
	return nil
}
