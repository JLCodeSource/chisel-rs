package harness

import "testing"

// DeniedAddr connects a client as user:pass with a single remote to a server
// whose ACL refuses everything, and returns the address the server names in
// `access to '<addr>' denied`: the server-side form the remote decoded to.
func DeniedAddr(t testing.TB, s *Server, user, pass, remote string) string {
	t.Helper()
	t.Fatal("harness.DeniedAddr not implemented")
	return ""
}
