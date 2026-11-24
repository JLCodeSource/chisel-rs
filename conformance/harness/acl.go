package harness

import (
	"regexp"
	"testing"
	"time"
)

var deniedRe = regexp.MustCompile(`access to '([^']*)' denied`)

// DeniedAddr connects a client as user:pass with a single remote to a server
// whose ACL refuses everything, and returns the address the server names in
// `access to '<addr>' denied`: the server-side form the remote decoded to.
func DeniedAddr(t testing.TB, s *Server, user, pass, remote string) string {
	t.Helper()
	r := Run(t, Cmd{Bin: ClientBin(t), Args: []string{
		"client", "--max-retry-count", "0", "--auth", user + ":" + pass, s.Addr(), remote,
	}}, 20*time.Second)
	out := r.Stdout + r.Stderr
	m := deniedRe.FindStringSubmatch(out)
	if m == nil {
		t.Fatalf("remote %q: no access denial (exit %d):\n%s", remote, r.Code, out)
	}
	return m[1]
}
