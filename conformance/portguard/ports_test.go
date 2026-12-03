package portguard_test

import (
	"go/ast"
	"go/parser"
	"go/token"
	"path/filepath"
	"regexp"
	"strconv"
	"testing"
)

// Fixed local ports collide when the four combos run concurrently (each has
// its own CHISEL_PORT_RANGE), so tests must take ports from harness.FreePort.
// This guard rejects port-shaped string literals in remotes, server addresses
// and --port values.

var digits = regexp.MustCompile(`^"\d+"$`)

var portLiteral = regexp.MustCompile(`^(\w+://)?([A-Za-z0-9.\-]+:)?\d{4,5}(/(tcp|udp))?(:\S*)?$`)

// Literals that are never bound or dialled, with the reason they are allowed.
var fixedPortAllow = map[string]string{
	"remote_syntax_test.go:65536":                        "invalid remote, rejected at parse time",
	"remote_syntax_test.go:localhost:99999":              "invalid remote, rejected at parse time",
	"remote_syntax_test.go:18981:localhost:abc":          "invalid remote, rejected at parse time",
	"remote_syntax_test.go:18981/tcp:127.0.0.1:8000/udp": "cross-protocol remote, rejected at parse time",
	"server_flags_test.go:99999":                         "out-of-range port, rejected before listen",
	"slow_defaults_test.go:8080":                         "the default port is the behaviour under test (B-021); serialised across combos by lockFixedPort",
	"slow_defaults_test.go:127.0.0.2:8080":               "the default port is the behaviour under test (B-021), bound on 127.0.0.2; serialised by lockFixedPort",
}

func TestNoFixedPortsInConformanceTests(t *testing.T) {
	files, err := filepath.Glob("../*_test.go")
	if err != nil {
		t.Fatal(err)
	}
	for _, f := range files {
		fset := token.NewFileSet()
		af, err := parser.ParseFile(fset, f, nil, 0)
		if err != nil {
			t.Fatal(err)
		}
		flag := func(lit *ast.BasicLit, why string) {
			s, err := strconv.Unquote(lit.Value)
			if err != nil {
				return
			}
			if _, ok := fixedPortAllow[filepath.Base(f)+":"+s]; ok {
				return
			}
			t.Errorf("%s: literal port %q (%s): use harness.FreePort", fset.Position(lit.Pos()), s, why)
		}
		isStr := func(e ast.Expr) *ast.BasicLit {
			if l, ok := e.(*ast.BasicLit); ok && l.Kind == token.STRING {
				return l
			}
			return nil
		}
		ast.Inspect(af, func(n ast.Node) bool {
			var list []ast.Expr
			switch x := n.(type) {
			case *ast.BasicLit:
				if x.Kind == token.STRING {
					if s, err := strconv.Unquote(x.Value); err == nil && portLiteral.MatchString(s) {
						flag(x, "remote or address")
					}
				}
			case *ast.CallExpr:
				list = x.Args
			case *ast.CompositeLit:
				list = x.Elts
			}
			for i := 0; i+1 < len(list); i++ {
				if l := isStr(list[i]); l != nil && l.Value == `"--port"` {
					if v := isStr(list[i+1]); v != nil && digits.MatchString(v.Value) {
						flag(v, "--port value")
					}
				}
			}
			return true
		})
	}
}
