// Command bench measures Rust chisel against Go chisel through a tunnel.
//
// It is black-box, like the conformance harness: it only runs the binaries.
// See README.md.
package main

import (
	"flag"
	"fmt"
	"os"
)

func main() {
	cfg := DefaultConfig()
	goBin := flag.String("go", os.Getenv("CHISEL_GO_BIN"), "Go chisel binary (env CHISEL_GO_BIN)")
	rustBin := flag.String("rust", os.Getenv("CHISEL_RUST_BIN"), "Rust chisel binary (env CHISEL_RUST_BIN)")
	quick := flag.Bool("quick", false, "local smoke run: one iteration, small sizes")
	flag.IntVar(&cfg.Iterations, "n", cfg.Iterations, "iterations (rounds of all combos)")
	flag.DurationVar(&cfg.Budget, "budget", cfg.Budget, "stop starting new rounds after this long (0 = none)")
	jsonOut := flag.String("json", "bench.json", "write the JSON report here")
	mdOut := flag.String("md", "bench.md", "write the markdown report here")
	threshold := flag.Float64("threshold", 0, "flag Rust/Go regressions beyond this fraction (0.25 = 25%); 0 disables")
	only := flag.String("combos", "", "comma-separated combos to run, e.g. go-rust (default all four)")
	chain := flag.String("chain", "", "comma-separated hop counts, e.g. 1,2,3: measure chain overhead (rust-rust, or go-go without -rust) instead of the combos")
	flag.Parse()
	if *quick {
		n, budget := cfg.Iterations, cfg.Budget
		cfg = QuickConfig()
		flag.Visit(func(f *flag.Flag) { // explicit flags still win over -quick
			switch f.Name {
			case "n":
				cfg.Iterations = n
			case "budget":
				cfg.Budget = budget
			}
		})
	}
	var rep Report
	var err error
	if *chain != "" {
		hops, perr := ParseHops(*chain)
		if perr != nil {
			fmt.Fprintln(os.Stderr, "bench:", perr)
			os.Exit(2)
		}
		impl, bin := "rust", *rustBin
		if bin == "" {
			impl, bin = "go", *goBin
		}
		rep, err = RunChain(cfg, impl, bin, hops, os.Stderr)
	} else {
		combos, perr := ParseCombos(*only)
		if perr != nil {
			fmt.Fprintln(os.Stderr, "bench:", perr)
			os.Exit(2)
		}
		rep, err = Run(cfg, map[string]string{"go": *goBin, "rust": *rustBin}, combos, os.Stderr)
	}
	if err != nil {
		fmt.Fprintln(os.Stderr, "bench:", err)
		os.Exit(1)
	}
	md := rep.Markdown()
	if *threshold > 0 && *chain == "" {
		regs := rep.Regressions(*threshold)
		md += fmt.Sprintf("\n**Regressions beyond %.0f%%:** ", *threshold*100)
		if len(regs) == 0 {
			md += "none\n"
		}
		for _, r := range regs {
			md += fmt.Sprintf("\n- %s: %.2fx", r.Metric, r.Ratio)
			fmt.Printf("::warning::bench regression %s %.2fx\n", r.Metric, r.Ratio)
		}
	}
	js, err := rep.JSON()
	if err == nil {
		err = os.WriteFile(*jsonOut, js, 0o644)
	}
	if err == nil {
		err = os.WriteFile(*mdOut, []byte(md), 0o644)
	}
	if err != nil {
		fmt.Fprintln(os.Stderr, "bench:", err)
		os.Exit(1)
	}
	fmt.Print(md)
	if len(rep.Errors) > 0 {
		fmt.Fprintf(os.Stderr, "bench: %d trial(s) failed\n", len(rep.Errors))
		os.Exit(1)
	}
}
