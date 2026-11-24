package conformance_test

import (
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// bins returns the server and client binaries under test, labelled, so
// root-level behaviour (help, version, usage errors) is checked on both.
func bins(t *testing.T) map[string]string {
	t.Helper()
	return map[string]string{"server-bin": harness.ServerBin(t), "client-bin": harness.ClientBin(t)}
}

func run(t *testing.T, bin string, args ...string) harness.Result {
	t.Helper()
	return harness.Run(t, harness.Cmd{Bin: bin, Args: args}, 10*time.Second)
}

func assertContains(t *testing.T, what, s string, subs ...string) {
	t.Helper()
	for _, sub := range subs {
		if !strings.Contains(s, sub) {
			t.Errorf("%s missing %q:\n%s", what, sub, s)
		}
	}
}

// B-001
// conformance:tags viable
func TestVersionFlagPrintsBareVersion(t *testing.T) {
	for name, bin := range bins(t) {
		for _, flag := range []string{"--version", "-v"} {
			t.Run(name+flag, func(t *testing.T) {
				r := run(t, bin, flag)
				v := strings.TrimSuffix(r.Stdout, "\n")
				if r.Code != 0 || v == "" || strings.ContainsAny(v, " \n") || r.Stderr != "" {
					t.Fatalf("want bare version on stdout, exit 0; got %+v", r)
				}
			})
		}
	}
}

// B-003
// conformance:tags viable
func TestVersionFlagOnlyAtRoot(t *testing.T) {
	for name, bin := range bins(t) {
		for _, cmd := range []string{"server", "client"} {
			t.Run(name+"-"+cmd, func(t *testing.T) {
				r := run(t, bin, cmd, "--version")
				if r.Code == 0 || r.Stdout != "" {
					t.Fatalf("%s --version must fail without stdout; got %+v", cmd, r)
				}
				assertContains(t, "stderr", r.Stderr, "Usage")
			})
		}
	}
}

// B-004 (the flags every implementation should accept)
// conformance:tags viable
func TestRootHelpFlags(t *testing.T) {
	for name, bin := range bins(t) {
		for _, flag := range []string{"--help", "-h"} {
			t.Run(name+flag, func(t *testing.T) {
				r := run(t, bin, flag)
				if r.Code != 0 {
					t.Fatalf("exit %d, want 0: %+v", r.Code, r)
				}
				assertContains(t, "stdout", r.Stdout, "Usage: chisel [options] <command>",
					"--version, -v", "--help, -h", "client", "server")
			})
		}
	}
}

// B-004 (bare command and single-dash/odd spellings of help)
// conformance:tags parity
func TestRootHelpVariants(t *testing.T) {
	for name, bin := range bins(t) {
		for _, args := range [][]string{{}, {"-help"}, {"--h"}} {
			t.Run(fmt.Sprintf("%s%v", name, args), func(t *testing.T) {
				r := run(t, bin, args...)
				if r.Code != 0 || r.Stderr != "" {
					t.Fatalf("want help on stdout, exit 0; got %+v", r)
				}
				assertContains(t, "stdout", r.Stdout, "Usage: chisel [options] <command>")
			})
		}
	}
}

// B-004 (Version / Read more footer)
// conformance:tags parity
func TestRootHelpFooter(t *testing.T) {
	for name, bin := range bins(t) {
		t.Run(name, func(t *testing.T) {
			ver := strings.TrimSpace(run(t, bin, "--version").Stdout)
			r := run(t, bin, "--help")
			assertContains(t, "stdout", r.Stdout, "Version:", ver, "Read more:", "https://github.com/jpillora/chisel")
		})
	}
}

// B-005 B-006
// conformance:tags viable
func TestCommandHelp(t *testing.T) {
	cases := []struct {
		name string
		bin  func(testing.TB) string
		cmd  string
		want []string
	}{
		{"server", harness.ServerBin, "server", []string{"Usage: chisel server [options]", "--port", "--keepalive"}},
		{"client", harness.ClientBin, "client", []string{"Usage: chisel client [options] <server> <remote> [remote] ...", "--max-retry-count", "--proxy"}},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			r := run(t, c.bin(t), c.cmd, "--help")
			if r.Code != 0 || r.Stderr != "" {
				t.Fatalf("want help on stdout, exit 0; got code=%d stderr=%q", r.Code, r.Stderr)
			}
			assertContains(t, "stdout", r.Stdout, c.want...)
		})
	}
}

// B-005 (Signals block and remote syntax help text)
// conformance:tags parity
func TestCommandHelpText(t *testing.T) {
	for _, cmd := range []string{"server", "client"} {
		t.Run(cmd, func(t *testing.T) {
			bin := harness.ServerBin(t)
			if cmd == "client" {
				bin = harness.ClientBin(t)
			}
			r := run(t, bin, cmd, "--help")
			assertContains(t, "stdout", r.Stdout, "Signals:", "SIGINT or SIGTERM", "SIGUSR2", "SIGHUP")
			if cmd == "client" {
				assertContains(t, "stdout", r.Stdout, "<remote>s are remote connections tunneled through the server",
					"example remotes", "R:<local-interface>:<local-port>:<remote-host>:<remote-port>/<protocol>")
			}
		})
	}
}

// B-007
// conformance:tags parity
func TestUnknownCommandExitsOne(t *testing.T) {
	for name, bin := range bins(t) {
		for _, cmd := range []string{"bogus", "version"} {
			t.Run(name+"-"+cmd, func(t *testing.T) {
				r := run(t, bin, cmd)
				if r.Code != 1 || r.Stdout != "" {
					t.Fatalf("want exit 1 and empty stdout; got %+v", r)
				}
				assertContains(t, "stderr", r.Stderr, "Usage: chisel [options] <command>", "Error:", cmd)
			})
		}
	}
}

// B-008 (failure and error on stderr, nothing on stdout; exit code is the parity part)
// conformance:tags viable
func TestParseErrorsFail(t *testing.T) {
	srv, cli := harness.ServerBin(t), harness.ClientBin(t)
	cases := []struct {
		name string
		bin  string
		args []string
	}{
		{"server-unknown-flag", srv, []string{"server", "--bogus"}},
		{"client-unknown-flag", cli, []string{"client", "--bogus", "localhost:1", "80"}},
		{"client-no-args", cli, []string{"client"}},
		{"client-no-remote", cli, []string{"client", "localhost:1"}},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			r := run(t, c.bin, c.args...)
			if r.Code == 0 || r.Stdout != "" {
				t.Fatalf("want failure with empty stdout; got %+v", r)
			}
			assertContains(t, "stderr", r.Stderr, "Usage: chisel "+c.args[0])
		})
	}
}

// B-008 (Go's exit code for usage errors is 1)
// conformance:tags parity
func TestParseErrorsExitOne(t *testing.T) {
	r := run(t, harness.ServerBin(t), "server", "--bogus")
	if r.Code != 1 {
		t.Fatalf("want exit 1, got %d", r.Code)
	}
	r = run(t, harness.ClientBin(t), "client")
	if r.Code != 1 {
		t.Fatalf("want exit 1, got %d", r.Code)
	}
}

// B-010
// conformance:tags viable
func TestShortFlags(t *testing.T) {
	port := harness.FreePort(t)
	p := harness.Spawn(t, harness.Cmd{Bin: harness.ServerBin(t), Args: []string{"server", "-p", fmt.Sprint(port), "-v"}})
	p.WaitLog(t, "Listening", 10*time.Second)
	// -v is --verbose: debug lines appear once a client handshakes.
	harness.StartClient(t, &harness.Server{Proc: p, Port: port}, fmt.Sprintf("127.0.0.1:%d:%s", harness.FreePort(t), harness.StartEcho(t)))
	p.WaitLog(t, "Handshaking", 10*time.Second)
	// every other flag is long-only
	r := run(t, harness.ServerBin(t), "server", "-a", "u:p")
	if r.Code == 0 {
		t.Fatalf("-a must not be a flag: %+v", r)
	}
}

// B-011
// conformance:tags parity
func TestSingleDashLongFlags(t *testing.T) {
	port := harness.FreePort(t)
	p := harness.Spawn(t, harness.Cmd{Bin: harness.ServerBin(t), Args: []string{"server", "-port", fmt.Sprint(port)}})
	p.WaitLog(t, "Listening on http://0.0.0.0:"+fmt.Sprint(port), 10*time.Second)
}
