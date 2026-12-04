package main

import (
	"bufio"
	"bytes"
	"fmt"
	"io"
	"net"
	"net/http"
	"os/exec"
	"strconv"
	"sync"
	"syscall"
	"time"
)

func version(bin string) string {
	out, err := exec.Command(bin, "--version").Output()
	if err != nil {
		return "unknown"
	}
	return string(bytes.TrimRight(out, "\r\n"))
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
	cmd      *exec.Cmd
	done     chan struct{}
	stopOnce sync.Once
	cpu, rss float64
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
// Later calls return the same figures, so a deferred stop is always safe.
func (p *proc) stop() (cpu, rss float64) {
	p.stopOnce.Do(func() {
		_ = p.cmd.Process.Signal(syscall.SIGTERM)
		select {
		case <-p.done:
		case <-time.After(3 * time.Second):
			_ = p.cmd.Process.Kill()
			<-p.done
		}
		p.cpu, p.rss = usage(p.cmd.ProcessState)
	})
	return p.cpu, p.rss
}

// pollInterval is how long waitUntil sleeps between tries. It bounds how late
// readiness is seen, so it must stay well under the gaps connect_ms compares
// (about 0.5 ms between combos, crs-16c); a refused dial to a port that is not
// listening yet costs tens of microseconds, so polling this often is cheap.
const pollInterval = 100 * time.Microsecond

// poller is the readiness waits' clock, sleep and dial, injectable so their
// resolution can be tested on virtual time.
type poller struct {
	now   func() time.Time
	sleep func(time.Duration)
	dial  func(addr string) error
}

var realPoller = poller{now: time.Now, sleep: time.Sleep, dial: func(addr string) error {
	c, err := net.DialTimeout("tcp", addr, 200*time.Millisecond)
	if err == nil {
		c.Close()
	}
	return err
}}

// waitDial polls addr until a TCP connection succeeds, the process behind it
// exits (dead), or within passes.
func waitDial(addr string, within time.Duration, dead <-chan struct{}) error {
	return realPoller.waitDial(addr, within, dead)
}

func (p poller) waitDial(addr string, within time.Duration, dead <-chan struct{}) error {
	return p.waitUntil(func() error { return p.dial(addr) }, addr, within, dead)
}

// waitTunnel retries probe (one request through the tunnel) until it
// succeeds, the client exits (dead), or within passes.
func (p poller) waitTunnel(probe func() error, within time.Duration, dead <-chan struct{}) error {
	return p.waitUntil(probe, "the tunnel", within, dead)
}

// waitUntil calls try every pollInterval until it succeeds, the process
// behind what is named exits (dead), or within passes.
func (p poller) waitUntil(try func() error, what string, within time.Duration, dead <-chan struct{}) error {
	deadline := p.now().Add(within)
	var last error
	for p.now().Before(deadline) {
		select {
		case <-dead:
			return fmt.Errorf("process exited before %s was ready", what)
		default:
		}
		if last = try(); last == nil {
			return nil
		}
		p.sleep(pollInterval)
	}
	return fmt.Errorf("%s not ready after %s: %v", what, within, last)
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

// startListening starts bin with args and waits until addr accepts a TCP
// connection (waitDial, up to 10 s), stopping the process if it never does.
func startListening(addr, bin string, args ...string) (*proc, error) {
	p, err := start(bin, args...)
	if err != nil {
		return nil, err
	}
	if err := waitDial(addr, 10*time.Second, p.done); err != nil {
		p.stop()
		return nil, err
	}
	return p, nil
}

// startServer starts serverBin (with any extra args) on a free local port and
// waits until it accepts connections, returning it with the URL a client
// connects to.
func startServer(serverBin string, args ...string) (*proc, string, error) {
	port, err := freePort()
	if err != nil {
		return nil, "", err
	}
	addr := "127.0.0.1:" + strconv.Itoa(port)
	srv, err := startListening(addr, serverBin,
		append([]string{"server", "--host", "127.0.0.1", "--port", strconv.Itoa(port)}, args...)...)
	if err != nil {
		return nil, "", err
	}
	return srv, "http://" + addr, nil
}

// StageError names the metric whose workload failed, so a failed trial can
// still report the metrics measured before it.
type StageError struct {
	Metric string
	Err    error
}

func (e *StageError) Error() string { return e.Metric + ": " + e.Err.Error() }
func (e *StageError) Unwrap() error { return e.Err }

func ms(d time.Duration) float64 { return float64(d) / float64(time.Millisecond) }

// runTrial starts a fresh server and client, drives the workloads through the
// tunnel and returns one value per metric.
func runTrial(cfg Config, clientBin, serverBin string) (map[string]float64, error) {
	bport, closeBackend, err := backend()
	if err != nil {
		return nil, err
	}
	defer closeBackend()
	lport, err := freePort()
	if err != nil {
		return nil, err
	}
	srv, serverURL, err := startServer(serverBin)
	if err != nil {
		return nil, err
	}
	defer srv.stop()
	t0 := time.Now()
	cli, err := startListening("127.0.0.1:"+strconv.Itoa(lport), clientBin, "client", serverURL,
		fmt.Sprintf("127.0.0.1:%d:127.0.0.1:%d", lport, bport))
	if err != nil {
		return nil, err
	}
	defer cli.stop()
	out := map[string]float64{"connect_ms": ms(time.Since(t0))}
	if err := driveTunnel(cfg, lport, t0, cli.done, out); err != nil {
		return out, err
	}

	out["client_cpu_s"], out["client_rss_mb"] = cli.stop()
	out["server_cpu_s"], out["server_rss_mb"] = srv.stop()

	if cfg.StdioBytes > 0 {
		v, err := stdioThroughput(clientBin, serverBin, bport, cfg.StdioBytes)
		if err != nil {
			return out, &StageError{Metric: stdioMetric(cfg), Err: err}
		}
		out[stdioMetric(cfg)] = v
	}
	return out, nil
}

// driveTunnel runs the workloads through a client's tunnel at local port
// lport, started at t0 (cliDone closes if it exits), and records
// tunnel_ready_ms, latency, throughput and concurrent_total_ms in out.
func driveTunnel(cfg Config, lport int, t0 time.Time, cliDone <-chan struct{}, out map[string]float64) error {
	// The first 1 B request to round-trip through the tunnel: the session is up
	// end to end, which is what a user waits for (crs-q9y). It also warms up
	// the keep-alive connection, so lazy setup is not billed to latency.
	hc := &http.Client{Timeout: 2 * time.Minute}
	probe := &http.Client{Timeout: 2 * time.Second, Transport: hc.Transport}
	if err := realPoller.waitTunnel(func() error { return get(probe, lport, 1) }, 10*time.Second, cliDone); err != nil {
		return &StageError{Metric: "tunnel_ready_ms", Err: err}
	}
	out["tunnel_ready_ms"] = ms(time.Since(t0))

	// Small-request latency: sequential, 1 B - 1 KB, on one keep-alive connection.
	var lat []float64
	for i := 0; i < cfg.LatencyReqs; i++ {
		size := 1 << (i % 11) // 1, 2, ... 1024
		t := time.Now()
		if err := get(hc, lport, size); err != nil {
			return &StageError{Metric: "latency_median_ms", Err: fmt.Errorf("%d B request %d: %w", size, i, err)}
		}
		lat = append(lat, ms(time.Since(t)))
	}
	out["latency_median_ms"] = Median(lat)
	out["latency_p95_ms"] = Percentile(lat, 95)

	for _, size := range cfg.Sizes {
		t := time.Now()
		name := fmt.Sprintf("throughput_%dMB_MBps", size/mb)
		if err := get(hc, lport, size); err != nil {
			return &StageError{Metric: name, Err: err}
		}
		out[name] = float64(size) / mb / time.Since(t).Seconds()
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
	close(errs)
	for e := range errs {
		if e != nil {
			return &StageError{Metric: "concurrent_total_ms", Err: e}
		}
	}
	out["concurrent_total_ms"] = ms(time.Since(t))
	return nil
}

func stdioMetric(cfg Config) string {
	return fmt.Sprintf("stdio_%dMB_MBps", cfg.StdioBytes/mb)
}

// stdioThroughput downloads size bytes from the backend through a client's
// stdio remote (an HTTP request written to its stdin, the response read from
// its stdout) and returns MB/s from the response head to the last byte. It
// uses a server of its own, so the main trial's CPU and RSS figures are
// unaffected.
func stdioThroughput(clientBin, serverBin string, bport, size int) (float64, error) {
	srv, serverURL, err := startServer(serverBin)
	if err != nil {
		return 0, err
	}
	defer srv.stop()
	cmd := exec.Command(clientBin, "client", serverURL,
		fmt.Sprintf("stdio:127.0.0.1:%d", bport))
	cmd.Stderr = io.Discard
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return 0, err
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return 0, err
	}
	if err := cmd.Start(); err != nil {
		return 0, err
	}
	defer func() { _ = cmd.Process.Kill(); _ = cmd.Wait() }()
	req := fmt.Sprintf("GET /%d HTTP/1.1\r\nHost: backend\r\nConnection: close\r\n\r\n", size)
	if _, err := io.WriteString(stdin, req); err != nil {
		return 0, err
	}
	resp, err := http.ReadResponse(bufio.NewReaderSize(stdout, 64<<10), nil)
	if err != nil {
		return 0, err
	}
	t := time.Now()
	n, err := io.Copy(io.Discard, resp.Body)
	if err != nil {
		return 0, err
	}
	if int(n) != size {
		return 0, fmt.Errorf("got %d bytes, want %d", n, size)
	}
	return float64(size) / mb / time.Since(t).Seconds(), nil
}
