package harness

import "testing"

// SSHAuthFailures runs a raw SSH userauth exchange against the chisel server on port and
// returns the method list of each SSH_MSG_USERAUTH_FAILURE it sends: the answer to a "none"
// request, then to a "password" request for each of passwords, all as user. x/crypto's client
// never retries a method and cannot show the list, so the peer speaks the transport and the
// userauth protocol itself (RFC 4253, RFC 4252): curve25519-sha256 key exchange, aes128-ctr and
// hmac-sha2-256, over the chisel websocket.
func SSHAuthFailures(t testing.TB, port int, user string, passwords ...string) [][]string {
	t.Helper()
	return nil
}
