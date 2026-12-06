# Cryptography and TLS configuration

The review of crs-wwxa.10: what chisel-rs negotiates, why, and where something weak is on
only for Go chisel parity. Each decision is pinned by a test, named in its section, so changing
a list is a visible, reviewed change: update this file with the test.

Wire parity with Go chisel comes first (it must interoperate in every client/server pairing),
so a primitive is removed only when Go cannot be affected.

## 1. SSH transport (client and server)

Both sides use `chisel_tunnel::ssh::preferred()` (`crates/tunnel/src/ssh.rs`): the vendored
russh's defaults, with Go's cipher order and no compression. The lists are chosen before any
extension is negotiated, so they are the same with and without `--extended`.
Tests: `chisel_tunnel::ssh::tests`.

| List | Offered, in order | Decision |
|---|---|---|
| Key exchange | `mlkem768x25519-sha256`, `curve25519-sha256`, `curve25519-sha256@libssh.org`, `diffie-hellman-group-exchange-sha256`, `diffie-hellman-group18/17/16/15-sha512`, `diffie-hellman-group14-sha256` | All forward-secret, none SHA-1, no group 1. The hybrid ML-KEM first is post-quantum for recorded traffic; Go's `x/crypto` supports it, and any peer without it falls to `curve25519-sha256`, which every Go version has. Group 14 (2048-bit) is the weakest and is kept for peers without elliptic curves. |
| Strict kex | `kex-strict-c/s-v00@openssh.com` (and `ext-info-c/s`) | On: closes the Terrapin prefix-truncation attack when the peer also supports it. |
| Ciphers | `aes128-gcm`, `aes256-gcm`, `chacha20-poly1305`, `aes128/192/256-ctr` | Go's order (`x/crypto/ssh/common.go`), AEAD first. No CBC, no 3DES, no RC4. The CTR modes are Go's own fallback and are used only with a peer that lacks GCM and ChaCha20, with an `-etm` MAC. |
| MACs | `hmac-sha2-512-etm`, `hmac-sha2-256-etm`, `hmac-sha2-512`, `hmac-sha2-256` | SHA-2 only. Go also lists `hmac-sha1`; we do not, because Go always offers a SHA-2 MAC too, so interop is unaffected. |
| Compression | `none` | `zlib` and `zlib@openssh.com` are **not** offered. Go offers no compression, so nothing is lost, and a decompressor before authentication is attack surface. (Fixed in this review: russh's default offered both.) |
| Host-key types | `ssh-ed25519`, `ecdsa-sha2-nistp256/384/521`, `rsa-sha2-512`, `rsa-sha2-256`, **`ssh-rsa`** | See below. |

**Weak, enabled for Go parity: `ssh-rsa` (RSA with SHA-1)** as a host-key signature algorithm.
chisel-rs' own server key is always ECDSA P-256 (§3), so it is never used with a chisel-rs
server. It matters only when a client connects to a Go server started with an RSA `--keyfile`
and an `x/crypto` that predates `rsa-sha2-*` (2021). Removing it needs the extended flag
plumbed to both SSH configs, because the lists are chosen before negotiation: filed as
crs-j7jc. The client's host key is then checked by fingerprint (§3), which does not rely on the
signature hash's collision resistance alone.

Client authentication is `password` only for Go clients (Go's server has only a password
callback) and ed25519 public keys for identities (decision 0006); no other key types and no
`ssh-rsa` are accepted from clients.

## 2. TLS (`wss://` and `https://`)

Both sides use rustls with its default provider and protocol set: **TLS 1.3 and TLS 1.2**, with
these suites only: the TLS 1.3 suites (AES-GCM, ChaCha20-Poly1305), and TLS 1.2 ECDHE with
AES-GCM or ChaCha20-Poly1305. There is no TLS 1.0/1.1, no static-RSA key exchange, no CBC,
no RC4/3DES and no compression, and nothing to turn on.
Go sets no `MinVersion` or `CipherSuites`, so its policy is whatever the Go release defines
(decision 0003); ours is at least as strict as any current Go. Tests:
`crates/client/src/tls.rs` (`tests`) and `crates/server/tests/tls_policy.rs` assert that every
suite either belongs to TLS 1.3 or is ECDHE with an AEAD.

| Setting | Behaviour | Decision |
|---|---|---|
| Server certificate check (client) | System roots, or `--tls-ca` instead of them; host name and chain verified | As Go (B-084). |
| `--tls-skip-verify` (client) | Logs `TLS verification disabled`, accepts any certificate chain and name, but **still verifies the handshake signature** (so the peer must hold the key of the certificate it sent) | Go's `InsecureSkipVerify` (B-085). It gives no protection against an active attacker: it is for tests and for pairing with `--fingerprint`, which pins the SSH host key inside the tunnel. Offered suites are the same (test). |
| Client certificate (mTLS) | `--tls-cert` and `--tls-key` both or neither: `Please specify client BOTH cert and key` (B-086) | As Go. |
| Server certificate (`--tls-key`, `--tls-cert`) | **Both or TLS is silently off** (plain HTTP), B-081 | Go parity, and a footgun: a server started with only one of them listens in the clear. It does log `Listening on http://…` rather than `https://`. In extended mode a warning would be an improvement; filed as part of the follow-on below only if the maintainer wants it. |
| Client CA (`--tls-ca` on the server) | Enables and requires client certificates (B-083); every client must chain to it | As Go. |
| `--tls-domain` (ACME) | Certificates from Let's Encrypt, TLS-ALPN-01 | As Go (B-082). The account key and the issued keys stay in the cache directory. |

## 3. Host keys and fingerprints

- **Algorithm.** The server's SSH host key is ECDSA P-256 (`--key` seed, `--keyfile`, or
  generated), the same as Go chisel.
- **From a seed (`--key`, deprecated).** `crates/core/src/keys.rs` derives the key from the seed
  with Go's `ccrypto` function: 2048 rounds of SHA-512 over the seed, then a deterministic random
  stream. This is bit-compatible with Go, so the same seed gives the same fingerprint. The
  consequence: **the key is exactly as strong as the seed**. A guessable seed gives a guessable
  host key, and anyone who learns the seed can impersonate the server. A seed is stretched, not
  salted. Use a generated key file instead (`--keygen`, then `--keyfile`); the server logs a
  deprecation notice for `--key`, as Go does. A chisel key string (`ck-…`) is a base64 encoding of
  the private scalar and is as secret as the key itself.
- **Key files.** `--keygen <path>` creates the file with mode `0600` on Unix. The mode applies
  only when the file is created: an existing file is truncated and keeps its mode (Go's
  `os.WriteFile` does the same), so check it. A key file is read as is; there is no
  permission check on read (Go has none). On Windows the file gets the directory's ACLs.
  An encrypted key file is refused (`ssh: this private key is passphrase protected`).
- **Fingerprint check (client).** `--fingerprint` takes a base64 SHA-256 of the server's host-key
  blob, or the legacy colon-separated MD5 form (logged as a notice). The comparison is exact;
  a prefix never matches. A mismatch aborts the connection with the actual value. **Without
  `--fingerprint` the client accepts any host key** (Go parity): an active attacker on the path
  can then impersonate the server and read or alter the tunnelled traffic and the credentials
  sent. With `wss://` and a verified certificate the TLS layer protects against that; with plain
  `ws://`, only `--fingerprint` does. The MD5 form is accepted for compatibility only.
  Filed as crs-63hg: a louder warning for an unpinned connection in extended mode.
- **Client identity keys (`--extended`).** ed25519 only, unencrypted OpenSSH format; the server
  matches the public key against the identities file by SHA-256 fingerprint (decision 0006).

## 4. Summary of what is weak and why

| Item | Why it is on | Follow-up |
|---|---|---|
| `ssh-rsa` (SHA-1) host-key signatures | Go server with an RSA key file and an old `x/crypto` | crs-j7jc |
| `diffie-hellman-group14-sha256` | A peer without elliptic curves | none: still SHA-2 and 2048-bit |
| TLS 1.2 | Go parity; older servers | none: only forward-secret AEAD suites |
| No `--fingerprint` accepts any host key | Go parity | crs-63hg |
| `--key` seeds | Go parity; deprecated in Go | none: documented above |
| `--tls-skip-verify` | Go parity; testing | none |
| Half a TLS configuration serves plain HTTP | Go parity (B-081) | none |
