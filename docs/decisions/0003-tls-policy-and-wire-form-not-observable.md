# 0003: B-088 and B-098 are not black-box observable

Status: accepted (bead pf-t75i).

## B-088: TLS version and cipher policy

Go sets no `MinVersion` or `CipherSuites`, so the policy is whatever the `crypto/tls` of the
Go release that built the binary defaults to, and it changes between Go releases. The Rust
port uses rustls, whose defaults differ by design (no legacy suites). A conformance test would
have to pin one Go release's policy and would pass go-go only by accident. The row is marked
`n/a`. If a security requirement ever fixes a policy (for example TLS 1.2+), it becomes a new
behaviour and a test of its own.

## B-098: wire form of a remote (`Encode`) and `UserAddr`

These are internal encodings. The wire form is pinned by `fixtures/remotes` (generated from Go
and consumed by the Rust tests) and by Go's unit tests; every tunnel test exercises it
implicitly, since a wrong encoding breaks the config handshake. The one text an operator sees
derived from `UserAddr` is the ACL denial message, covered by `TestACLConfigDeniedMessages`.
The row is marked `n/a`.
