# Client keys (ed25519)

A chisel-rs client can sign in with an SSH key instead of a password: an ed25519 key made with
`ssh-keygen`, which a chisel-rs server lists in an **identities file**. It is a chisel-rs
extension ([decision 0006](decisions/0006-client-key-identity.md)), so both sides need
`--extended`. Go chisel has no client keys. A chisel-rs client with a key still signs in to Go
chisel with its `--auth` password, and Go clients sign in to a chisel-rs server with identities by
password as before (see [Go chisel](#go-chisel) below).

## 1. Make a key

On the client machine, with OpenSSH's own tool:

```sh
ssh-keygen -t ed25519 -N '' -C 'ci-runner' -f ~/.chisel/id_ed25519
```

- **ed25519 only**, for now. Other types are refused, with a message naming the type.
- **No passphrase** (`-N ''`). The client runs unattended, so an encrypted key fails at start-up
  with `client key is encrypted: not supported`. Protect the file instead (`chmod 600`, which
  `ssh-keygen` already sets).
- The public half, `~/.chisel/id_ed25519.pub`, goes to the server. Its fingerprint, which the
  logs on both sides print, is what `ssh-keygen -lf ~/.chisel/id_ed25519.pub` shows
  (`SHA256:…`).

## 2. List it on the server

An identities file maps each **identity name** to its public keys and what it may reach:

```json
{
  "ci": {
    "keys": ["ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAA… ci-runner"],
    "remotes": ["^127.0.0.1:5432$", "^R:0.0.0.0:8080$"]
  },
  "alice": {
    "keys": [
      "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAA… alice@laptop",
      "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAA… alice@phone"
    ],
    "remotes": [""]
  }
}
```

Each `keys` entry is a line of a `.pub` file, pasted as it is. Start the server with it:

```sh
chisel server --extended --identities /etc/chisel/identities.json --port 8080
```

- **Names** are non-empty and contain no `:`.
- **`keys`** is required, and each key may appear under one identity only: the key decides who
  the client is.
- **`remotes`** works exactly like an authfile user's list: regular expressions matched against
  the remote's address (`host:port`, `R:host:port`, `socks`), `""` or `"*"` for anything, and
  nothing at all when it is absent or empty. Anchor the patterns (`^…$`); the server warns about
  unanchored ones.
- **Unknown fields fail the load.** This file grants access, so a misspelt field is an error, not
  something to ignore.
- It can sit next to `--authfile` and `--auth`. Password users and key identities are separate,
  even with the same name (the server warns when a name is in both).
- **Key-only servers:** with identities and no password users at all, password sign-in is
  **closed**. Go chisel, with no users, accepts any password; a chisel-rs server with
  identities does not, so listing only keys never leaves a password door open.

## 3. Use it on the client

```sh
chisel client --extended --identity ~/.chisel/id_ed25519 https://chisel.example.com 5432
```

- `CHISEL_IDENTITY` does the same as `--identity`. It holds the path, or the key itself (the text
  starting `-----BEGIN OPENSSH PRIVATE KEY-----`), which suits container and CI secrets.
- `--identity` without `--extended` is a usage error, `flag --identity requires --extended`.
- With `--auth user:pass` as well, the key is tried first, under that user name, and the
  password is the fallback (below), **only if you pin the server with `--fingerprint`**: a server
  that refuses the key might be an impostor, and it would collect the password. Without `--auth`, the client signs in with an empty user name,
  and the server finds the identity from the key alone.
- Once signed in, the client logs `Authenticated as identity ci (key SHA256:…)`, and the server
  logs `Open (user=ci key=SHA256:… addr=… remotes=…)`.

## Revoking a key

The server watches the identities file, as it watches `--authfile`. Remove a key, or move it to
another identity, and every session signed in with it **closes at once**:

```
server: session#3: key SHA256:… for identity ci was revoked; closing
```

This is stricter than for password users: Go keeps a removed user's open session and only stops
its new tunnels. A change to `remotes` alone applies to new tunnels, as for the authfile. A file
that no longer parses is logged (`Failed to reload the identities file: …`), and the server keeps
the last good one.

## Failures

- **Unknown key:** the server logs `Login failed for key SHA256:… (<addr>)`. With `--auth`, the
  client logs `Server did not accept the client key (Go chisel, chisel-rs without
  --extended/--identities, or key not authorised): using password` and signs in by password,
  provided `--fingerprint` is set. Without a pinned fingerprint the client sends no password and
  fails with `… not sending the --auth password to a server that is not pinned: set --fingerprint
  to allow the fallback`. Without `--auth`, the client fails with `server does not accept client keys, and no --auth password
  is set`.
- **Right key, wrong name:** a key presented as user `bob` that belongs to `alice` is refused,
  `Login failed for key SHA256:… as "bob": key belongs to "alice"`.
- **Outside `remotes`:** `access to '<address>' denied`, as for an authfile user.

## Go chisel

- **A Go client** never uses a key. Against a chisel-rs server with identities it signs in by
  password as always, and its session's `Open` line is Go's.
- **A Go server** advertises passwords only. A chisel-rs client with `--identity` tries its key
  once, which Go refuses without logging anything; then it uses `--auth` (pin the Go server with
  `--fingerprint`, or the client refuses to send it), or fails with the message above when there
  is none.
- A chisel-rs server without `--extended` or `--identities` behaves exactly like Go.

## With a chain

In a one-command chain ([chaining.md](chaining.md#one-command-for-a-whole-chain)), `--identity`
signs in to the **last** hop. The jump hops take the client's settings from the chain file, which
has no per-hop key yet.

## Tests

`conformance/ext/identity_test.go` runs all of this end to end, with keys made fresh for each
run:

- **rust-rust:**
  - a key accepted, with its `remotes` enforced;
  - an unknown key, with and without `--auth`;
  - a user name that doesn't match the key;
  - password and key users side by side;
  - a key-only server refusing passwords;
  - revocation by live reload;
  - a change to `remotes` applying to new tunnels;
  - an invalid reload keeping the old identities;
  - the identity bound on the last hop of a chain.
- **rust-go:** a chisel-rs client with a key against Go chisel, with and without `--auth`.
- **go-rust:** a Go client against a chisel-rs server with identities.
