# Upstream notes

Bugs found in the Go reference (`upstream/chisel/`, jpillora/chisel) while porting it. The port
matches Go's behaviour, bugs included, and conformance tests pin that behaviour, so a fix
upstream would show up here as a failing go-go test. These notes are what a report upstream
would say.

Nothing here has been filed. Filing an issue on jpillora/chisel is outward-facing and needs the
maintainer's approval first.

## `CHISEL_SSH_TIMEOUT` is never applied

**Behaviour:** B-158 in [behaviour.md](behaviour.md). **Pinned by:**
`TestSSHTimeoutDoesNotAbortStalledSSHHandshake` (`conformance/env_timeouts_test.go`).

- `client/client.go:193` reads `CHISEL_SSH_TIMEOUT` (default 30s) into `ssh.ClientConfig.Timeout`.
- `client/client_connect.go:110` then runs the SSH handshake over the WebSocket with
  `ssh.NewClientConn`, which never looks at `Timeout`. In `golang.org/x/crypto/ssh`, that field is
  only used by `ssh.Dial`, and only to bound the TCP connect (`net.DialTimeout`), not the handshake.
- So a server (or proxy) that completes the WebSocket upgrade and then stalls keeps the client
  waiting until the connection drops, however low `CHISEL_SSH_TIMEOUT` is set. The upgrade itself
  is bounded (`CHISEL_WS_TIMEOUT`, B-157); nothing bounds the SSH handshake.

**Reproduce:** run a client with `CHISEL_SSH_TIMEOUT=1s --max-retry-count 0` against a server that
completes the `chisel-v3` WebSocket upgrade and then never writes. The client is still waiting
seconds later; it never logs a timeout or gives up.

**Possible fix upstream:** set a deadline on the connection around the handshake, e.g.
`conn.SetDeadline(time.Now().Add(c.sshConfig.Timeout))` before `ssh.NewClientConn` and
`conn.SetDeadline(time.Time{})` after it succeeds (the WebSocket `net.Conn` wrapper must honour
deadlines). Or drop the variable if a bounded handshake isn't wanted.

**If it is fixed upstream:** the port follows. Apply the same bound in the Rust client
(`crates/client/src/connect.rs`, around `ssh_session`) and invert the conformance test.
