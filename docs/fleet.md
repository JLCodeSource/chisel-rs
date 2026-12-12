# Fleet admin

Administering several chisel-rs nodes from one identity, as [decision 0015](decisions/0015-fleet-admin.md)
designs it. It is a chisel-rs extension: Go chisel peers and sessions without `--extended` never see it.

**What exists today:** a node can describe itself, show its pushable config and its admin audit, and
stream events; it bounds every admin by its own limits file; and it can **plan** a signed bundle:
verify it and answer the diff it would make, which changes nothing. `apply`, discovery, push and the
GUI follow.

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
| `--admin-limits <file>` | the node's limits (below); without it, the defaults |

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

Codes: `denied`, `invalid`, `limit`, `conflict`, `not-in-scope`, `need-approvals`, `stale`,
`rate-limited`. A session may hold four admin channels and one `watch`.

| Op | Answer |
|---|---|
| `describe` | `node` (the host key's `SHA256:` fingerprint), `name`, `version`, `extensions`, `listen`, `networks`, `links` (empty until discovery), `config` (`seq`, `hash`, `applied`), `limits` |
| `config.get` | `seq`, `hash`, `generations` and `config`: each identity's `remotes`, `mappings` and `vpn`, and the global policy. Never a key, a password, an `admin` grant or an extension's section |
| `audit.get` | with `after` (a cursor) and `limit` (default 100, at most 1000): `entries`, `next` and `more` |
| `watch` | `{}`, then `{"id": …, "event": {"kind": …}}` frames: `session-up`, `session-down`, `config` (a reload changed the pushable config), `limit`, `lagged` |
| `plan` | with `bundle` (the bundle document as a string, so its signed bytes arrive as signed): `ok`, `seq`, `hash`, `diff`, `refused`, `needs`, `effects` and `confirm_secs`. Needs the `operator` role. Changes nothing |

`seq` is 0 and `generations` is empty until `apply` exists.

## Limits

The node's own file, `--admin-limits`, bounds every admin whatever its grant says. A bundle cannot
change it. It is read at start (a file that does not load stops the start) and again whenever it
changes; a change that does not load is logged and the previous limits stay.

```json
{
  "scopes": ["identities.vpn", "identities.mappings", "policy", "listen"],
  "ceiling": {
    "vpn_allow_within": ["10.0.0.0/8"],
    "listen_within": ["10.0.0.0/8", "127.0.0.0/8"],
    "listen_ports": "1024-65535",
    "mappings_max": 20,
    "never_internal": true
  },
  "approvals": 2,
  "apply": "auto",
  "max_grant_days": 7
}
```

| Key | Meaning | Default |
|---|---|---|
| `scopes` | the most any admin may change here; a grant's scopes are intersected with it (`identities` covers `identities.vpn`) | `identities.vpn`, `identities.mappings`, `policy` |
| `ceiling.vpn_allow_within` | every pushed `vpn.allow` network lies within one of these | unbounded |
| `ceiling.listen_within`, `listen_ports` | the addresses and ports a pushed `listen` may bind | no address; `1024-65535` |
| `ceiling.mappings_max` | a cap on a pushed `mappings.max` | none |
| `ceiling.never_internal` | a pushed mapping may not forward to an internal address block | `true` |
| `approvals` | a floor for distinct signers, raising the grant's | 1 |
| `apply` | `auto` or `local-approval` (read now, acted on by `apply`) | `auto` |
| `max_grant_days` | a grant ending later, or never, is not agreed | the `--admin-max-grant` bound only |

Unknown keys fail the load, as in the identities file; the keys of later steps (`pull`, `join_*`) are
refused until a node acts on them.

## Plan

`plan` takes a signed bundle and checks it as an apply will: the signatures (each by a key in the
grant's `signers`, enough distinct ones for the higher of the grant's and the node's `approvals`), the
`target` (this node's id), the time, and the per-node override, merged into the shared config. A bundle
short of signers still gets its diff, with `ok: false` and `needs: {"approvals": 2, "have": 1}`.

**What a bundle may carry.** `identities` (each identity's `remotes`, `mappings` and `vpn`, by name),
`policy` (the global policy file's `allow` and `deny`) and `listen` (`host` and `port`). A bundle with a
key, a certificate, an `admin` grant or an unknown field is refused whole (`invalid`), never trimmed;
`vpn`, `extensions`, `forwards` and `limits` are refused as "not pushable yet".

**The node's files win.** A pushed field is an overlay on the node's own: a field the node's identities
or policy file sets is not pushable, so a pushed value that differs from it is refused (`conflict`).
Planning back what `config.get` showed changes nothing. A bundle can name only identities the node
has: identities and their keys are created locally.

**Each path is decided on its own**: refused if it is outside the admin's scopes on this node
(`not-in-scope`), set locally (`conflict`), does not parse (`invalid`) or is past a ceiling (`limit`);
otherwise it is in `diff` as `{"path", "from", "to"}`. Then the node's files with every accepted field in
place go through the same strict loader as a start; a result that does not load refuses the bundle.

```json
{"ok": true, "seq": 1, "hash": "sha256:…",
 "diff": [{"path": "identities.bob.mappings", "from": null, "to": {"max": 2}}],
 "refused": [],
 "needs": {"approvals": 1, "have": 1},
 "effects": ["re-checks the live sessions of identity bob against its new policy"],
 "confirm_secs": 0}
```

`confirm_secs` is 60 when the push may cut the admin off: it moves the listener, or changes the policy
of the identity the session signed in as. `plan` and `apply` share a token bucket of 10 a minute per
session (`rate-limited`).

## Audit

Every admin session (its start and end) and every request, refused or not, is logged and appended to
the audit file, readable by its owner only: `seq`, `time`, `session`, `identity`, `fingerprint`,
`role`, `peer`, `pq` (the key exchange was post-quantum), `op`, `result` and, for a refusal,
`reason`. A plan's entry adds `bundle`: its `seq`, `hash`, `signers`, the diff's `paths` and the
`verdict` (`ok`, `refused` or `need-approvals`). The API cannot edit or clear it.

With `--require-pq` the server offers only post-quantum key exchange, so every admin session uses
it.

## Reaching a node behind a firewall

Admin runs on the node's own SSH server, so whatever reaches that server reaches admin. A node that
cannot be dialled publishes its server port through a reverse tunnel to a node that can
(`chisel client … gateway R:127.0.0.1:2222:127.0.0.1:8080`), and the admin's client dials through
it. The two hops authenticate and pin independently, and the gateway only relays.

**A node that is only a client** cannot be administered yet. It will serve the same channel, with the
same grant and audit, on a session it accepts or dials: [decision 0017](decisions/0017-role-symmetry.md)
§3.8 and the beads after it. The wire types, the grant, the limits and the planner already live in the
shared core crate (`chisel_core::fleet`), so a client node will bound and plan exactly as a server does.
