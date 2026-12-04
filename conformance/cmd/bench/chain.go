package main

import (
	"fmt"
	"io"
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// ChainMetrics lists the metrics a chain trial produces for cfg, in report
// order: the measured client's set-up, the tunnel workloads, and the CPU of
// every chisel process in the chain.
func ChainMetrics(cfg Config) []MetricDef {
	var defs []MetricDef
	for _, d := range Metrics(Config{Sizes: cfg.Sizes}) {
		switch d.Name {
		case "server_cpu_s", "client_cpu_s", "server_rss_mb", "client_rss_mb":
		default:
			defs = append(defs, d)
		}
	}
	return append(defs, MetricDef{Name: "total_cpu_s", Unit: "s"})
}

// RunChain runs impl's binary bin over each hop count (ABAB, like Run) and
// reports every metric with ratios against one hop. Failed trials are
// recorded in the report, as in Run.
func RunChain(cfg Config, impl, bin string, hops []int, log io.Writer) (Report, error) {
	if bin == "" {
		return Report{}, fmt.Errorf("no %s binary given", impl)
	}
	fn := func(tr Trial) (map[string]float64, error) { return runChainTrial(cfg, bin, tr.Combo.Hops) }
	samples, errs, meta := runTrials(cfg, ChainCombos(impl, hops), fn, log)
	meta.Versions = map[string]string{impl: version(bin)}
	return BuildChainReport(meta, ChainMetrics(cfg), samples).WithErrors(errs), nil
}

// runChainTrial builds a chain of hops: hops-1 SOCKS hops (a server with
// --socks5 and a client with a socks remote, each client after the first
// reaching its server through the previous hop's SOCKS remote, as in
// conformance/chain_test.go's TestChainThreeHopsTCP), then the measured
// client, which reaches the last server through the last SOCKS hop and
// forwards a local port to the backend. Earlier hops are up end to end before
// the measured client starts, so connect_ms and tunnel_ready_ms are its own
// set-up through the chain. total_cpu_s is the CPU of every chisel process.
func runChainTrial(cfg Config, bin string, hops int) (map[string]float64, error) {
	bport, closeBackend, err := backend()
	if err != nil {
		return nil, err
	}
	defer closeBackend()
	var procs []*proc
	defer func() {
		for _, p := range procs {
			p.stop()
		}
	}()
	proxy := ""
	for range hops - 1 {
		srv, serverURL, err := startServer(bin, "--socks5")
		if err != nil {
			return nil, err
		}
		procs = append(procs, srv)
		socks, cli, err := startSocksHop(bin, proxy, serverURL, bport)
		if cli != nil {
			procs = append(procs, cli)
		}
		if err != nil {
			return nil, err
		}
		proxy = "socks5://" + socks
	}
	srv, serverURL, err := startServer(bin)
	if err != nil {
		return nil, err
	}
	procs = append(procs, srv)
	lport, err := freePort()
	if err != nil {
		return nil, err
	}
	t0 := time.Now()
	cli, err := startListening("127.0.0.1:"+strconv.Itoa(lport), bin,
		clientArgs(proxy, serverURL, fmt.Sprintf("127.0.0.1:%d:127.0.0.1:%d", lport, bport))...)
	if err != nil {
		return nil, err
	}
	procs = append(procs, cli)
	out := map[string]float64{"connect_ms": ms(time.Since(t0))}
	if err := driveTunnel(cfg, lport, t0, cli.done, out); err != nil {
		return out, err
	}
	total := 0.0
	for _, p := range procs {
		cpu, _ := p.stop()
		total += cpu
	}
	procs = nil
	out["total_cpu_s"] = total
	return out, nil
}

// clientArgs is a chisel client of serverURL with remote, through proxy if
// it is not empty.
func clientArgs(proxy, serverURL, remote string) []string {
	args := []string{"client"}
	if proxy != "" {
		args = append(args, "--proxy", proxy)
	}
	return append(args, serverURL, remote)
}

// startSocksHop starts a client of serverURL (through proxy, if any) with a
// SOCKS remote on a free local port, and waits until a request to the backend
// round-trips through it, so the hop is up end to end. It returns the SOCKS
// address and the client (nil if it did not start).
func startSocksHop(bin, proxy, serverURL string, bport int) (string, *proc, error) {
	port, err := freePort()
	if err != nil {
		return "", nil, err
	}
	addr := "127.0.0.1:" + strconv.Itoa(port)
	cli, err := startListening(addr, bin, clientArgs(proxy, serverURL, addr+":socks")...)
	if err != nil {
		return "", nil, err
	}
	hc := &http.Client{Timeout: 2 * time.Second, Transport: &http.Transport{
		DialContext: harness.SocksDialContext(addr), DisableKeepAlives: true,
	}}
	if err := realPoller.waitTunnel(func() error { return get(hc, bport, 1) }, 10*time.Second, cli.done); err != nil {
		return "", cli, fmt.Errorf("SOCKS hop at %s: %w", addr, err)
	}
	return addr, cli, nil
}

// ParseHops parses -chain's comma-separated hop counts, such as "1,2,3":
// distinct and positive, including 1, the baseline.
func ParseHops(s string) ([]int, error) {
	var hops []int
	seen := map[int]bool{}
	for _, f := range strings.Split(s, ",") {
		n, err := strconv.Atoi(strings.TrimSpace(f))
		if err != nil || n < 1 || seen[n] {
			return nil, fmt.Errorf("-chain %q: want distinct hop counts of at least 1, such as 1,2,3", s)
		}
		seen[n] = true
		hops = append(hops, n)
	}
	if !seen[1] {
		return nil, fmt.Errorf("-chain %q: include 1, the hop count the ratios are against", s)
	}
	return hops, nil
}
