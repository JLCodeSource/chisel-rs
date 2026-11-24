// Package covreport turns `go tool covdata` output into a coverage gap report.
package covreport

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

func ParsePercent(string) ([]PkgCov, error) { return nil, nil }
func ParseFunc(string) (FuncReport, error)  { return FuncReport{}, nil }
func UserFacing(string) bool                { return false }
func MissingPackages([]PkgCov) []string     { return nil }
func Report([]PkgCov, FuncReport) string    { return "" }
