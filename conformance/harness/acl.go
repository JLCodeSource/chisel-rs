package harness

import (
	"regexp"
	"testing"
)

var deniedRe = regexp.MustCompile(`access to '([^']*)' denied`)

// DeniedAddr connects a client as user:pass with a single remote to a server
// whose ACL refuses everything, and returns the address the server names in
// `access to '<addr>' denied`: the server-side form the remote decoded to.
func DeniedAddr(t testing.TB, s *Server, user, pass, remote string) string {
	t.Helper()
	r := RunClient(t, "--auth", user+":"+pass, s.Addr(), remote)
	out := r.Stdout + r.Stderr
	m := deniedRe.FindStringSubmatch(out)
	if m == nil {
		t.Fatalf("remote %q: no access denial (exit %d):\n%s", remote, r.Code, out)
	}
	return m[1]
}
