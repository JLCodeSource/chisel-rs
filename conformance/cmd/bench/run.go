package main

import (
	"fmt"
	"io"
	"net"
	"net/http"
	"os/exec"
	"runtime"
	"strconv"
	"sync"
	"syscall"
	"time"
)

const (
	kb = 1000
	mb = 1000 * kb
)

// Config sizes a benchmark run.
type Config struct {
	Iterations  int
	Quick       bool
	LatencyReqs int           // sequential small requests per trial
	Sizes       []int         // bulk transfer sizes in bytes
	Concurrency int           // simultaneous tunnelled connections
	ConcBytes   int           // bytes per concurrent connection
	Budget      time.Duration // stop starting new rounds after this; 0 = none
}

// DefaultConfig is what CI runs.
func DefaultConfig() Config {
	return Config{Iterations: 7, LatencyReqs: 500, Sizes: []int{1 * mb, 10 * mb, 100 * mb},
		Concurrency: 50, ConcBytes: 100 * kb, Budget: 8 * time.Minute}
}

// QuickConfig is a local smoke run.
func QuickConfig() Config {
	return Config{Iterations: 1, Quick: true, LatencyReqs: 30, Sizes: []int{1 * mb},
		Concurrency: 8, ConcBytes: 10 * kb}
}

// Metrics lists the metrics a trial produces for cfg, in report order.
func Metrics(cfg Config) []MetricDef {
	defs := []MetricDef{
		{Name: "connect_ms", Unit: "ms"},
		{Name: "latency_median_ms", Unit: "ms"},
		{Name: "latency_p95_ms", Unit: "ms"},
	}
	for _, s := range cfg.Sizes {
		defs = append(defs, MetricDef{Name: fmt.Sprintf("throughput_%dMB_MBps", s/mb), Unit: "MB/s", HigherBetter: true})
	}
	return append(defs,
		MetricDef{Name: "concurrent_total_ms", Unit: "ms"},
		MetricDef{Name: "server_cpu_s", Unit: "s"},
		MetricDef{Name: "client_cpu_s", Unit: "s"},
		MetricDef{Name: "server_rss_mb", Unit: "MB"},
		MetricDef{Name: "client_rss_mb", Unit: "MB"},
	)
}

// Run executes the ABAB schedule for every combo whose binaries exist in bins
// (keys "go" and "rust") and reports the results.
func Run(cfg Config, bins map[string]string, log io.Writer) (Report, error) {
	var combos []Combo
	for _, c := range AllCombos() {
		if bins[c.Client] != "" && bins[c.Server] != "" {
			combos = append(combos, c)
		}
	}
	if len(combos) == 0 {
		return Report{}, fmt.Errorf("no binaries given")
	}
	var samples []Sample
	start := time.Now()
	done := 0
	rounds := Schedule(combos, cfg.Iterations)
	for i, tr := range rounds {
		if cfg.Budget > 0 && tr.Iteration > 0 && tr.Iteration > done && time.Since(start) > cfg.Budget {
			fmt.Fprintf(log, "budget %s exhausted after %d iteration(s)\n", cfg.Budget, done)
			break
		}
		fmt.Fprintf(log, "[%d/%d] iteration %d: %s\n", i+1, len(rounds), tr.Iteration+1, tr.Combo.Name())
		vals, err := runTrial(cfg, bins[tr.Combo.Client], bins[tr.Combo.Server])
		if err != nil {
			return Report{}, fmt.Errorf("%s: %w", tr.Combo.Name(), err)
		}
		for k, v := range vals {
			samples = append(samples, Sample{tr.Combo.Name(), k, v})
		}
		if (i+1)%len(combos) == 0 {
			done = tr.Iteration + 1
		}
	}
	meta := Meta{Time: time.Now().UTC().Format(time.RFC3339), Iterations: done, Quick: cfg.Quick,
		NumCPU: runtime.NumCPU(), GOOS: runtime.GOOS, GOARCH: runtime.GOARCH, Versions: map[string]string{}}
	for k, b := range bins {
		if b != "" {
			meta.Versions[k] = version(b)
		}
	}
	return BuildReport(meta, Metrics(cfg), samples), nil
}

func version(bin string) string {
	out, err := exec.Command(bin, "--version").Output()
	if err != nil {
		return "unknown"
	}
	return string(trimNL(out))
}

func trimNL(b []byte) []byte {
	for len(b) > 0 && (b[len(b)-1] == '\n' || b[len(b)-1] == '\r') {
		b = b[:len(b)-1]
	}
	return b
}

func freePort() (int, error) {
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return 0, err
	}
	defer l.Close()
	return l.Addr().(*net.TCPAddr).Port, nil
}

// proc is a chisel child process whose resource usage is read after exit.
type proc struct {
	cmd  *exec.Cmd
	done chan struct{}
}

func start(bin string, args ...string) (*proc, error) {
	cmd := exec.Command(bin, args...)
	cmd.Stdout, cmd.Stderr = io.Discard, io.Discard
	if err := cmd.Start(); err != nil {
		return nil, err
	}
	p := &proc{cmd: cmd, done: make(chan struct{})}
	go func() { _ = cmd.Wait(); close(p.done) }()
	return p, nil
}

// stop terminates the process and returns its CPU seconds and peak RSS in MB.
func (p *proc) stop() (cpu, rss float64) {
	_ = p.cmd.Process.Signal(syscall.SIGTERM)
	select {
	case <-p.done:
	case <-time.After(3 * time.Second):
		_ = p.cmd.Process.Kill()
		<-p.done
	}
	ru, ok := p.cmd.ProcessState.SysUsage().(*syscall.Rusage)
	if !ok {
		return 0, 0
	}
	cpu = float64(ru.Utime.Nano()+ru.Stime.Nano()) / 1e9
	rss = float64(ru.Maxrss) / 1024 // KB on linux
	if runtime.GOOS == "darwin" {
		rss = float64(ru.Maxrss) / (1024 * 1024) // bytes
	}
	return cpu, rss
}

func waitDial(addr string, within time.Duration, dead <-chan struct{}) error {
	deadline := time.Now().Add(within)
	for time.Now().Before(deadline) {
		select {
		case <-dead:
			return fmt.Errorf("process exited before %s was ready", addr)
		default:
		}
		if c, err := net.DialTimeout("tcp", addr, 200*time.Millisecond); err == nil {
			c.Close()
			return nil
		}
		time.Sleep(2 * time.Millisecond)
	}
	return fmt.Errorf("%s not ready after %s", addr, within)
}

// backend serves N zero bytes at /N.
func backend() (port int, closeFn func(), err error) {
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return 0, nil, err
	}
	buf := make([]byte, 1*mb)
	h := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		n, _ := strconv.Atoi(r.URL.Path[1:])
		w.Header().Set("Content-Length", strconv.Itoa(n))
		for n > 0 {
			k := min(n, len(buf))
			if _, err := w.Write(buf[:k]); err != nil {
				return
			}
			n -= k
		}
	})
	srv := &http.Server{Handler: h}
	go func() { _ = srv.Serve(l) }()
	return l.Addr().(*net.TCPAddr).Port, func() { _ = srv.Close() }, nil
}

func get(c *http.Client, port, size int) error {
	resp, err := c.Get("http://127.0.0.1:" + strconv.Itoa(port) + "/" + strconv.Itoa(size))
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	n, err := io.Copy(io.Discard, resp.Body)
	if err != nil {
		return err
	}
	if int(n) != size {
		return fmt.Errorf("got %d bytes, want %d", n, size)
	}
	return nil
}

func ms(d time.Duration) float64 { return float64(d) / float64(time.Millisecond) }

// runTrial starts a fresh server and client, drives the workloads through the
// tunnel and returns one value per metric.
func runTrial(cfg Config, clientBin, serverBin string) (map[string]float64, error) {
	bport, closeBackend, err := backend()
	if err != nil {
		return nil, err
	}
	defer closeBackend()
	sport, err := freePort()
	if err != nil {
		return nil, err
	}
	lport, err := freePort()
	if err != nil {
		return nil, err
	}
	srv, err := start(serverBin, "server", "--host", "127.0.0.1", "--port", strconv.Itoa(sport))
	if err != nil {
		return nil, err
	}
	srvStopped := false
	var cli *proc
	defer func() {
		if cli != nil {
			cli.stop()
		}
		if !srvStopped {
			srv.stop()
		}
	}()
	if err := waitDial("127.0.0.1:"+strconv.Itoa(sport), 10*time.Second, srv.done); err != nil {
		return nil, err
	}
	t0 := time.Now()
	cli, err = start(clientBin, "client", "http://127.0.0.1:"+strconv.Itoa(sport),
		fmt.Sprintf("127.0.0.1:%d:127.0.0.1:%d", lport, bport))
	if err != nil {
		return nil, err
	}
	if err := waitDial("127.0.0.1:"+strconv.Itoa(lport), 10*time.Second, cli.done); err != nil {
		return nil, err
	}
	out := map[string]float64{"connect_ms": ms(time.Since(t0))}

	// Warm up one request so lazy setup is not billed to the first metric.
	hc := &http.Client{Timeout: 2 * time.Minute}
	if err := get(hc, lport, 1); err != nil {
		return nil, err
	}

	// Small-request latency: sequential, 1 B - 1 KB, on one keep-alive connection.
	var lat []float64
	for i := 0; i < cfg.LatencyReqs; i++ {
		size := 1 << (i % 11) // 1, 2, ... 1024
		t := time.Now()
		if err := get(hc, lport, size); err != nil {
			return nil, err
		}
		lat = append(lat, ms(time.Since(t)))
	}
	out["latency_median_ms"] = Median(lat)
	out["latency_p95_ms"] = Percentile(lat, 95)

	for _, size := range cfg.Sizes {
		t := time.Now()
		if err := get(hc, lport, size); err != nil {
			return nil, err
		}
		out[fmt.Sprintf("throughput_%dMB_MBps", size/mb)] = float64(size) / mb / time.Since(t).Seconds()
	}

	// Many concurrent tunnelled connections, one request each.
	cc := &http.Client{Timeout: 2 * time.Minute, Transport: &http.Transport{DisableKeepAlives: true}}
	var wg sync.WaitGroup
	errs := make(chan error, cfg.Concurrency)
	t := time.Now()
	for i := 0; i < cfg.Concurrency; i++ {
		wg.Add(1)
		go func() { defer wg.Done(); errs <- get(cc, lport, cfg.ConcBytes) }()
	}
	wg.Wait()
	out["concurrent_total_ms"] = ms(time.Since(t))
	close(errs)
	for e := range errs {
		if e != nil {
			return nil, e
		}
	}

	out["client_cpu_s"], out["client_rss_mb"] = cli.stop()
	cli = nil
	out["server_cpu_s"], out["server_rss_mb"] = srv.stop()
	srvStopped = true
	return out, nil
}
