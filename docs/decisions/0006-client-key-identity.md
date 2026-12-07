# 0006: Client key identity (ed25519) as an extension (v0.3)

Status: accepted and implemented (design bead crs-10g.6.1, parent crs-10g.6; built in
crs-10g.6.2 server, crs-10g.6.3 client and crs-10g.6.4 tests and docs; see
[client-keys.md](../client-keys.md)).

Builds on [0005](0005-extension-mode.md) (extension mode), §2 "Authentication-time
extensions". Go source references are relative to `upstream/chisel/`. The extension flag is
written `--extended` below; its final name is open on crs-10g.1.

## Context

Go chisel authenticates clients by password only (§3.2 of [protocol.md](../protocol.md)). The
maintainer decided (crs-10g.6) to add client public-key authentication as an extension: ed25519
keys, authorised per user. It is also the identity that VPN mode (crs-10g.2) and dynamic
mappings (crs-10g.7) will authorise against.

What Go does, which this design must not break:

| Area | Go behaviour | Cite |
|---|---|---|
| Authfile format | JSON object `map[string][]string`: key `"user:pass"`, value a list of address regexes. Any other value shape (an object, a number) fails the whole file with `Invalid JSON`. | `share/settings/users.go:210-213` |
| Authfile keys | `ParseAuth` splits on the first `:`. A key without `:` fails the file (`Invalid user:pass string`). `"alice:"` is user `alice` with an **empty password**. | `share/settings/user.go:10-16`, `users.go:217-220` |
| Authfile values | `""` or `"*"` allow everything; anything else is compiled as a regex (unanchored ones get a warning). An empty list allows nothing. | `users.go:221-235`, `user.go:24-33` |
| No users | If the index is empty, **any** password is accepted. | `server/server.go:199-203` |
| Failed login | `Login failed for user %q (%s)` at info. | `server/server.go:207-210` |
| ACL at run time | Checked on `config`, then re-resolved from the live index **on every channel**, so a reload applies to new tunnels of connected clients. A user who disappears before `config` is disconnected. Live sessions are not closed on reload. | `server/server_handler.go:68-81`, `:166-175` |
| Reload | Watches the authfile's parent directory, debounces 100 ms, reconciles symlink swaps every second, keeps the old index if the new file is invalid. | `users.go:111-175`, `:155-158` |
| SSH auth methods | The server has only a `PasswordCallback`, so a failed attempt advertises `password` only. | `server/server.go:118` |
| Flags | Server: `--key` (deprecated host-key **seed**), `--keyfile`, `--keygen` (ECDSA P-256 PEM, or an inline `ck-` seed), `--authfile`, `--auth`. Client: `--auth`, `--fingerprint`, `--tls-key` (TLS client-certificate key). No client flag is called `--key`. | `server/server.go:25-35`, `client/client.go:33-56`, `share/ccrypto/keys_helpers.go:13` |

So a Go server cannot read an authfile that carries keys in any form that would help:
- A per-user object fails the whole file.
- A key written as a "remote" becomes an address regex that Go grants.
- A `key:alice` entry becomes a *password* user `key` whose password is `alice`.
- `alice:` gives alice an empty password.

Every way of putting keys in the authfile is either rejected by Go or silently grants access on
a Go server. Keys therefore cannot live in the authfile.

**A divergence found while checking.** The chisel-rs server keeps russh's default method set
(`MethodSet::server_supported()`: `none`, `password`, `publickey`, `hostbased`,
`keyboard-interactive`; `crates/server/src/session.rs` `ssh_config`), so a failed attempt
advertises five methods where Go advertises one. All but `password` are rejected, so this is not
a security hole, but it is visible on the wire: a raw SSH peer can tell chisel-rs from Go
without `--extended`. That contradicts 0005's premise that the two are indistinguishable. It is
filed as **crs-lzf** (fix: `methods = password` in plain mode). This design relies on that fix.

## Decision

### 1. Key format

- **Client private key:** an OpenSSH private key file (`-----BEGIN OPENSSH PRIVATE KEY-----`),
  type **ed25519**, as written by `ssh-keygen -t ed25519`. v1 reads **unencrypted** keys only: the
  client runs unattended, and an encrypted key fails at start-up with
  `client key is encrypted: not supported`. A passphrase source can be added later.
- **Public keys** (server side): OpenSSH single-line form, `ssh-ed25519 AAAA… comment`, so the
  output of `ssh-keygen -y` or a `.pub` file pastes in unchanged. The comment is kept for logs only.
- **Fingerprints** in logs and in the capability answer are OpenSSH's
  `SHA256:<base64, no padding>`, the format `ssh-keygen -lf` prints, so operators can match them.
- **Other key types later.** The key type is negotiated by SSH itself (the algorithm in the auth
  request), so adding `ecdsa-sha2-nistp256`, `rsa-sha2-512` or `sk-ssh-ed25519@openssh.com` is
  not a capability change (§6). Until a type is supported, the identities file rejects it at load
  with an error naming the type.
- **Not chisel's `ck-` seeds or `--keygen` output.** Those derive an ECDSA key from a string (a
  password in disguise) and serve the server's host key. Client identity should come from the
  standard tool and format. A `chisel client --keygen` convenience can be a later bead.
- **SSH certificates** (a CA signing user keys) would suit fleets. They are a possible `identity`
  v2 (§6), not part of v1.

### 2. Where keys live: a separate identities file

A new server file, JSON like the authfile, read only by chisel-rs with `--extended`:

```json
{
  "alice": {
    "keys": [
      "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGg... alice@laptop",
      "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIK3... alice@phone"
    ],
    "remotes": ["^0.0.0.0:3000$", "^R:0.0.0.0:8080$"]
  },
  "ci": {
    "keys": ["ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIM9... ci-runner"],
    "remotes": ["*"]
  }
}
```

Rules:

- **The top-level key is the identity name.** It must be non-empty and contain no `:`, so it can
  never be mistaken for a `user:pass`.
- **`keys`** is required and non-empty. Each public key may appear under **one** identity only;
  a duplicate fails the load. The key is the credential, so it must map to exactly one name.
- **`remotes`** uses the authfile's value semantics exactly (`""`/`"*"` allow all, otherwise
  regexes, a warning for unanchored ones), matched against the same `UserAddr()` strings
  (protocol.md §4.2). Absent or empty means **nothing is allowed**, as for an authfile user with
  an empty list.
- **Unknown fields fail the load.** This file grants permissions. A misspelt field, or a field
  that only a newer chisel-rs understands (§8), must not be silently ignored. This is stricter
  than Go's config decoding on purpose; the Go-compatible authfile is not affected.
- **One file per server.** It can be the only credential source (key-only servers), or sit next
  to `--authfile` / `--auth`.

**Password users and key identities are separate principals.** The same name may appear in
both. The server then logs a warning at load (`name "alice" is both a password user and a key
identity; they are separate`), and logs always show the auth method (§5), so the two are never
confused. Password users keep exactly Go's rules. Key identities follow this file.

Alternatives considered:

- **Keys inside the authfile.** Impossible without breaking Go or silently granting access on a
  Go server (Context table). Rejected.
- **An OpenSSH `authorized_keys`-style file** (`chisel-user="alice" ssh-ed25519 …`). Pasting would
  be easy, but the ACL needs lists of regexes per identity, and feature permissions for later
  extensions (§8). Encoding those as per-line options would be awkward and error-prone. JSON keeps
  the authfile's model and its reload code. Rejected.
- **Identity name = SSH username, authorised by key** (OpenSSH's model, one `authorized_keys` per
  user). Equivalent in power, but it makes the username the lookup key. That allows one key under
  several names, which complicates revocation and auditing. Here the key selects the identity, and
  the username must agree (§4).

### 3. Flags and configuration

**Server:** `--identities <path>`, valid only with `--extended` (0005 §1: an extension flag without
`--extended` is a parse error that names it). No environment variable, matching Go's
`--authfile`. Embedding: `server::Config.identities: String` (path, `""` = none).

**Client:** a path to the private key, valid only with `--extended`. The flag is
`--identity` / `CHISEL_IDENTITY` (like `ssh -i`; the bead's working name was `--key` /
`CHISEL_CLIENT_KEY`), because chisel already has two other "keys":
- the server's `--key` is the deprecated host-key *seed*;
- the client's `--tls-key` is the TLS client-certificate key.

A third, unrelated `--key` on the client invites mistakes in scripts and docs (open question 1,
answered).

The environment variable holds a path, or the key itself if it starts with
`-----BEGIN OPENSSH PRIVATE KEY-----`, mirroring how Go's `--keyfile` accepts an inline `ck-` key.
That's convenient for containers and CI secrets. Embedding: `client::Config.identity: String`,
with the same two forms.

### 4. The authentication flow (russh on both sides)

Client, with `--extended` and `--identity`:

1. `authenticate_publickey(username, key)`.
   - The username is the user part of `--auth` when one is given, so password fallback and logs
     use the same name.
   - Otherwise it is empty. The server identifies the client by its key, not by the username.
   - russh runs the standard two-step exchange (offer, then signature).
2. **Accepted:** go on to `config`, offering `identity` (§6).
3. **Rejected** (the key is unknown, or the server is Go chisel or chisel-rs without `--extended`
   or `--identities`):
   - With `--auth`, log at info `Server did not accept the client key (Go chisel, chisel-rs
     without --extended/--identities, or key not authorised): using password`, then
     authenticate by password exactly as today.
   - Without `--auth`, fail like any authentication failure today, with the reason in the error:
     `server does not accept client keys, and no --auth password is set`.

Server, with `--extended`:

- **Advertised methods:** `password`, plus `publickey` **only while the identities index is
  non-empty**. Without `--extended`, or with no identities, it advertises `password` alone
  (after the divergence fix in Context), byte-identical to Go.
- **`auth_publickey_offered`:** accept the offer only if the key is in the index, so unknown keys
  cost no signature check.
- **`auth_publickey`:** russh verifies the signature. Then look up the identity by key and
  enforce two things:
  - the key must be ed25519 (v1);
  - the username must be empty or equal to the identity's name. A client presenting alice's key
    as `bob` is rejected and logged.

  Store the principal `{name, key fingerprint}` on the session.
- **Password auth is unchanged, with one deliberate exception.** Go accepts *any* password when
  there are no users (`server.go:201-203`). With `--extended` and a **non-empty identities index**,
  an empty password index means password auth is **closed**, not open. An operator who configures
  only keys must not be left with an open password door. This is the only behaviour change, it
  needs both flags, and it gets its own test and a behaviour.md extension row.
- **Consistency with `config`.** A session authenticated by key must offer `identity` in its
  `config` (0005 §2). If it doesn't (a confused or hostile client), the server replies with the
  failure `identity extension not negotiated` and closes the session. A password session may still
  offer `identity` (a client that fell back), and the answer simply leaves it out.

Go peers are never affected:
- A Go client never tries `publickey`.
- A Go server is sent at most one rejected `publickey` attempt, only by a chisel-rs client that
  has `--extended --identity`. That is within the x/crypto default of 6 attempts. The Go server
  logs nothing for it, because no callback runs.

### 5. Reload, revocation and logging

- **Reload:** the identities file is watched with the same mechanism as the authfile (parent
  directory, 100 ms debounce, symlink reconcile; shared code in `crates/server/src/users.rs`). An
  invalid file is logged (`Failed to reload the identities file: …`) and the previous index is
  kept, as Go does for the authfile.
- **Revocation is immediate.** After a successful reload, every live session whose key is no
  longer in the index, or now belongs to a different identity name, is **closed**, logged at info
  as `session#N: key SHA256:… for identity alice was revoked; closing`.
  - This is stronger than Go's password model, which keeps a live session and only re-checks new
    channels.
  - It is needed because extension traffic such as VPN packets is not per-channel, so "new
    channels only" would leave a revoked key connected.
- **ACL changes** without revocation apply the Go way: `remotes` is re-resolved by identity name
  on every new channel. Feature permissions (§8) are re-resolved at each use, as their designs
  define.
- **Logs** (info unless stated):
  - load: `Loading identities file <path>` and `<n> identities, <m> keys`;
  - unanchored-pattern and duplicate-name warnings, as for the authfile;
  - success: the session `Open` line gains `key=SHA256:…`, for key sessions only:
    `Open (user=alice key=SHA256:… addr=… remotes=…)`. Password sessions keep Go's exact line;
  - failure: `Login failed for key SHA256:… (<addr>)` for an unknown key, and
    `Login failed for key SHA256:… as "bob": key belongs to "alice" (<addr>)` for a username
    mismatch;
  - client: `Authenticated as identity alice (key SHA256:…)` after `config`, or the fallback line
    in §4.
  - Private key material is never logged, and full public keys only at debug.

### 6. The `identity` capability

- **Name and version:** `identity`, version 1, in the 0005 offer
  (`"Offer":{"identity":[1], …}`), sent by a client that has `--identity`.
- **Server answer:**
  - For a session authenticated by key, `Accept` includes `"identity":1`, and the answer carries
    what the server bound:
    `"Data":{"identity":{"Name":"alice","Key":"SHA256:…"}}`. The client logs it, so the operator
    sees which identity the server resolved.
  - For a password session, `identity` is left out of `Accept`.
- **`Data`** (per-extension answer data, keyed by capability name) is a small addition to 0005's
  answer envelope, which defined only `V` and `Accept`. It's additive: a 0005 client ignores
  unknown keys. Flagged for review below.
- **What would bump the version:** a change of meaning (for example the username rule in §4, or
  certificate-based identity). New key *types* do not (§1).

### 7. Embedding API

- `server::Config.identities` and `client::Config.identity` (§3) are new fields on the
  `#[non_exhaustive]` configs (decision 0004). Setting one without `extended` is a config error.
- `Client::extensions()` (0005 §7) reports `identity` and the bound name and fingerprint.
- A programmatic `Server::set_identities(...)`, mirroring Go's `AddUser`/`ResetUsers`, is a later
  bead. v1 is file-based.

### 8. The per-identity ACL model, for later extensions

The identity object (§2) is the unit of authorisation for every extension:

- **One field per feature**, defined by that feature's design. `remotes` is Go's. The
  others are defined where their features are: `vpn` (assigned addresses, allowed routes) in
  [0007](0007-vpn-mode.md) §7, with `offer`, `reach` and `deny` added by
  [0013](0013-reverse-vpn.md) §3; `mappings` (which bind addresses, port ranges and destinations
  the identity may add at run time) in [0011](0011-dynamic-mappings.md) §3.
- **Deny by default.** An absent or empty field grants nothing. A field's grammar is strict, and
  an unknown field fails the load (§2), so an older server never ignores a newer permission.
- **Live.** Permissions are looked up by identity name in the current index each time they are
  used, as Go does for `remotes` per channel. Revoking a key closes its sessions (§5).
- **Extension features are granted to key identities only.** Password users keep Go's model,
  `remotes` only. A feature that wants password users too must argue for it in its own design.
- **Audit.** Every grant and refusal of an extension feature is logged with the identity name and
  key fingerprint.

### 9. Test plan

- **Parity suite:** unchanged, and passes in the 0005 `EXTENDED=1` lane. Plain mode advertising
  `password` only gets a fixture-level check, because Go clients can't observe it.
- **Unit tests** (server and client crates):
  - identities file parsing: valid; duplicate key; `:` in a name; unknown field; unsupported
    key type; empty `keys`; `remotes` semantics;
  - OpenSSH fingerprints, against `ssh-keygen -lf` output pinned in `fixtures/`;
  - client key loading: OpenSSH ed25519; encrypted key refused; inline env form;
  - the "closed, not open" password rule;
  - the `config` consistency rule.
- **Extension suite** (`conformance/ext/`, 0005 §6), **rust-rust:**
  - key accepted, with `remotes` enforced;
  - unknown key, with fallback to `--auth` and without it;
  - username mismatch rejected;
  - mixed password users and key identities on one server;
  - key-only server refuses every password;
  - revocation by live reload closes the session;
  - an ACL change applies to new channels;
  - an invalid reload keeps the old index;
  - the client and server log lines.
- **Extension suite, Go fallback:**
  - *rust-go* (Rust client `--extended --identity`, Go server): with `--auth` it connects by
    password and logs the fallback line; without it, it fails with the stated reason. The Go
    server's log shows no chisel-level difference.
  - *go-rust* (Go client, Rust server `--extended --identities`): password auth exactly as
    before, and a Go client never sees `publickey` used against it.
- Fixtures: test ed25519 key pairs generated once into `fixtures/` (test-only keys, public in the
  repo, clearly named as such).
- Implemented (crs-10g.6.4): every case above is in `conformance/ext/identity_test.go`. The keys
  there are made fresh for each run (`harness.NewClientKey`), not kept in `fixtures/`, so the
  repo holds no key material. The operator guide is [client-keys.md](../client-keys.md).

## Consequences

- Key auth works without touching the Go-compatible authfile, and the same files keep working on
  a Go server.
- Operators get standard keys (`ssh-keygen`), standard fingerprints and immediate revocation.
- VPN and dynamic mappings have a ready authorisation unit (§8) and an audit trail.
- Costs:
  - a second credential file and watcher;
  - one deliberate behaviour change behind two flags (the empty-password-index rule);
  - an added `Data` field in 0005's answer envelope.

## Open questions for review

1. The client flag name: `--identity` / `CHISEL_IDENTITY` (recommended) or the bead's `--key` /
   `CHISEL_CLIENT_KEY`.
   *Answered:* `--identity` / `CHISEL_IDENTITY`. The client already has two other "keys" (the
   server's deprecated `--key` host-key seed and the client's `--tls-key`), and a third, unrelated
   `--key` would invite mistakes in scripts and docs. `--identity` reads like `ssh -i`. The merged
   client takes it (`crates/cli/src/cmd/client.rs`, `crates/client/src/identity.rs`); see B-189 in
   `docs/behaviour.md` and [client-keys.md](../client-keys.md).
2. Accept the `Data` addition to the 0005 answer envelope (§6)?
3. Should extension permissions ever be grantable to password users (§8)? This design says no.
4. Wire names: identity uses only standard SSH methods and the `config` capability, so it needs
   no `<name>@<domain>` names of its own. The domain stays a placeholder until crs-10g.1's open
   question is answered (0005 §4).
5. A passphrase source for encrypted client keys (§1), now or later?
