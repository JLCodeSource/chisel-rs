# Fleet admin

Administering several chisel-rs nodes from one identity, as [decision 0015](decisions/0015-fleet-admin.md)
designs it. It is a chisel-rs extension: Go chisel peers and sessions without `--extended` never see it.

**What exists today is the read-only part:** a node can describe itself, show its pushable config and
its admin audit, and stream events. Nothing changes a node's config yet. Signed bundles, `plan`,
`apply`, node limits, discovery, push and the GUI follow.

## Turning it on

Admin needs two things on the node, and either alone does nothing.

**The flag.** `--admin` (or `CHISEL_ADMIN`), with `--extended`, `--extension-domain` and
`--identities`:

```bash
chisel server --extended --extension-domain fleet.example --identities identities.json --admin --admin-name gw-a --keyfile host.key
```

| Flag | Meaning |
|---|---|
| `--admin-name <label>` | a display label in `describe` |
| `--admin-max-grant <days>` | the longest `not_after` a grant may have (default 30) |
| `--admin-audit <file>` | the audit file (default `<identities>.admin-audit.jsonl`) |

**The grant.** An `admin` object on a key identity in the identities file:

```json
{
  "ops-laptop": {
    "keys": ["ssh-ed25519 AAAA… ops"],
    "admin": { "role": "reader", "scopes": ["policy"] }
  }
}
```

| Field | Meaning |
|---|---|
| `role` | `reader`, `operator` or `owner`; without a role the identity is no admin |
| `scopes` | which parts of the config the identity may touch (0015 §6); none by default |
| `not_after` | when the grant ends (RFC 3339); required above `reader` |
| `signers` | `SHA256:` fingerprints of the keys whose bundle signatures count (used by `apply`, later) |
| `approvals` | distinct signers a bundle needs (default 1; used later) |

The identities file reloads while the server runs, so granting and revoking need no restart. A
reload that removes a grant closes that identity's admin channels, and so does the grant's expiry.
A file with an `admin` field on a node without `--admin` is refused, never ignored. So are a grant
longer than `--admin-max-grant`, an unknown field or scope, and an identity with certificates but no
key. An admin identity gets no `remotes` from its grant: tunnelling is a separate permission.

## The channel

The admin's client offers `"admin": [1]`, signs in by key and opens `admin@<extension-domain>` on
that session. No new port or listener exists. When the server agrees, the answer's `Data.admin`
holds the `role` and `scopes`. When it does not, the server logs why.

Each frame is a 4-byte big-endian length and one JSON object, at most 1 MiB, one request at a time:

```json
{"id": 1, "op": "describe"}
{"id": 1, "ok": {}}
{"id": 2, "error": {"Code": "invalid", "Text": "unknown operation"}}
```

Codes: `denied`, `invalid`, `limit`, `conflict`. A session may hold four admin channels and one
`watch`.

| Op | Answer |
|---|---|
| `describe` | `node` (the host key's `SHA256:` fingerprint), `name`, `version`, `extensions`, `listen`, `networks`, `links` (empty until discovery), `config` (`seq`, `hash`, `applied`), `limits` |
| `config.get` | `seq`, `hash`, `generations` and `config`: each identity's `remotes`, `mappings` and `vpn`, and the global policy. Never a key, a password, an `admin` grant or an extension's section |
| `audit.get` | with `after` (a cursor) and `limit` (default 100, at most 1000): `entries`, `next` and `more` |
| `watch` | `{}`, then `{"id": …, "event": {"kind": …}}` frames: `session-up`, `session-down`, `config` (a reload changed the pushable config), `limit`, `lagged` |

`seq` is 0 and `generations` is empty until `apply` exists.

## Audit

Every admin session (its start and end) and every request, refused or not, is logged and appended to
the audit file, readable by its owner only: `seq`, `time`, `session`, `identity`, `fingerprint`,
`role`, `peer`, `pq` (the key exchange was post-quantum), `op`, `result` and, for a refusal,
`reason`. The API cannot edit or clear it.

With `--require-pq` the server offers only post-quantum key exchange, so every admin session uses
it.

## Reaching a node behind a firewall

Admin runs on the node's own SSH server, so whatever reaches that server reaches admin. A node that
cannot be dialled publishes its server port through a reverse tunnel to a node that can
(`chisel client … gateway R:127.0.0.1:2222:127.0.0.1:8080`), and the admin's client dials through
it. The two hops authenticate and pin independently, and the gateway only relays.

**A node that is only a client** cannot be administered yet. It will serve the same channel, with the
same grant and audit, on a session it accepts or dials: [decision 0017](decisions/0017-role-symmetry.md)
§3.8 and the beads after it. The wire types and the grant already live in the shared core crate.
