# Upstreaming chisel's russh patches

chisel-rs builds on a patched russh 0.65.4 (`vendor/russh`, published as `chisel-rs-russh`). Its 15
patches are listed in [`vendor/russh/CHISEL_PATCHES.md`](../../vendor/russh/CHISEL_PATCHES.md).
This page classifies each one, and this folder holds ready-to-submit patch series for the ones
that belong upstream, so the fork can shrink over time.

**Nothing here has been submitted.** Opening issues or pull requests on russh is the maintainer's
decision and action. The bead (crs-xaa) records that the fork was deliberately kept in November
2026; this is the material for the day that changes.

## Upstream status (checked 2026-12-03)

- `warp-tech/russh` redirects to **`Eugeny/russh`**, which is still the canonical repository.
- **No release after v0.65.4** (2026-11-21). `main` is 6 commits ahead: an SNTRUP761 hybrid key
  exchange, per-direction cipher negotiation, certificate authentication with a hash algorithm, and
  direct public-key authentication.
- **None of our 15 patches is fixed or superseded upstream**, so none can be dropped yet. Upstream
  `ChannelType::Unknown { typ }` still discards a channel's extra data, and there is no hook for
  unknown global requests, no custom channel open, no host-key signer.
- Those 6 commits touch three files the series below also touches (`russh/src/client/encrypted.rs`,
  `russh/src/client/mod.rs`, `russh/src/server/kex.rs`). The series is built and tested on v0.65.4,
  and needs a rebase onto `main` before submission (`git am -3`; see the checklist).

## Classification

| # | Patch | Verdict | Upstream series |
|---|---|---|---|
| 1 | Accept the `SSH-chisel-v3-` identification string | **chisel-only as is**: RFC 4253 §4.2 requires `SSH-2.0-` (or `SSH-1.99-`); chisel's Go peers send `SSH-chisel-v3-…`. Upstreamable only **generalised**, as a server/client config option listing extra accepted protocol versions (default `["2.0", "1.99"]`). Not prepared here: it needs a new API design. | none (keep) |
| 2 | Server hook for unknown channel types, keeping the extra data | **upstreamable as is** (generic extension point) | 04 |
| 3 | Server hook for unknown global requests with a reply payload | **upstreamable as is** | 04 |
| 4 | Server-initiated channels of any type (`server::Handle::channel_open_custom`) | **upstreamable as is** | 04 |
| 5 | Client global request with a reply payload | **upstreamable as is** | 04 |
| 6 | Client channel open of any type with extra data | **upstreamable as is** | 04 |
| 7 | Client hook for server-opened channels of unknown type, with extra data | **upstreamable as is** | 04 |
| 8 | Server global request with a reply payload | **upstreamable as is** | 04 |
| 9 | Client keeps the description of a refused channel open | **upstreamable as is** (bug fix: the description was dropped) | 01 |
| 10 | Client reports why the session ended even when the shutdown fails | **upstreamable as is** (bug fix) | 02 |
| 11 | One packet per write (`PacketWriter`/`flush_into`) | **chisel-only**: a trade-off for message-framed transports (chisel's WebSocket turns each write into a message). On plain TCP it only adds syscalls. Could be offered **generalised** as an opt-in config flag, but the case is weak; keep. | none (keep) |
| 12 | Flush the SSH identification string | **upstreamable as is** (bug fix: a buffering transport held the id line back) | 03 |
| 13 | Client hook for unknown global requests with a reply payload | **upstreamable as is** (mirror of 3) | 04 |
| 14 | Server host-key signer hook (`server::Config::host_key_signer`) | **upstreamable generalised as it already is**: a hook, useful beyond chisel (hardware keys, agents, a cached key pair). The chisel-specific part (signing with ring) stays in chisel. | 05 |
| 15 | Server keeps the description of a refused channel open | **upstreamable as is** (bug fix, mirror of 9) | 01 |

If series 01–05 were all accepted, the fork would keep only patches 1 and 11. With a generalised
version of patch 1 upstream, only patch 11 would remain.

## The series

Each folder is a `git format-patch` series against **russh v0.65.4**, with upstream's paths
(`russh/src/…`). The `CHISEL PATCH` markers are removed, and comments that used chisel as their
example are reworded neutrally.

| Folder | Suggested PR title | Commits | Tests it carries | Tests to add before submitting |
|---|---|---|---|---|
| `01-fix-open-failure-description` | fix: keep the peer's description when a channel open is refused | 2 (client, server) | none in russh (chisel covered it in its conformance suite) | a packet-level unit test per side: feed `CHANNEL_OPEN_FAILURE` with a description and assert `ChannelOpenFailure::Other { code, reason }` (the server side has `process_packet` test helpers in `server/encrypted.rs`) |
| `02-fix-disconnect-reason` | fix(client): report the real disconnect reason when the shutdown after an error also fails | 1 | none in russh | a client over a mock stream whose read fails (reset) and whose `shutdown` fails too; assert `Handler::disconnected` gets `DisconnectReason::Error` |
| `03-fix-flush-ssh-id` | fix: flush the SSH identification string | 1 | none in russh | a handshake over a transport that holds writes until `flush` (a `BufWriter`-like wrapper); without the fix it never completes |
| `04-extension-hooks` | feat: extension hooks for custom channel types and global requests, with payloads | 7 (server and client hooks, custom channel opens, global requests with reply payloads, one refactor) | `tests::channels::test_client_answers_unknown_global_request`, `test_client_refuses_unknown_global_request_by_default` | loopback tests for the rest: a client opens a custom channel with extra data and the server hook sees type and data; the server opens one and the client hook sees it; server-side `global_request_unknown` success and failure payloads; `send_global_request` unchanged for stock requests |
| `05-host-key-signer` | feat(server): `Config::host_key_signer`, a hook that signs the key exchange hash | 1 | `tests/test_host_key_signer.rs`: a signer returning `None` is called once and russh still signs; a signer's (bad) signature is what the client checks | none |

**PR descriptions.** Each commit message states what it changes and why, written for russh
reviewers. For the PR body:

- **01:** when a peer refuses a channel open, russh dropped the description it sent (for example a
  dial error) and kept only the reason code. Both sides now return
  `ChannelOpenFailure::Other { code, reason: description }`, so applications can show the
  peer's text.
- **02:** after a connection reset, `Session::run` returned the shutdown error before telling the
  handler how the session ended, so `Handler::disconnected` never saw the real cause.
- **03:** the identification line was written without a flush, so a buffering transport (anything
  that is not a raw socket) could hold it back and stall the handshake.
- **04:** generic extension points for protocols built on SSH, such as tunnels:
  - channel types russh does not know reach the handler with their extra data, on both sides, and
    either side can open them;
  - unknown global requests reach a handler that can answer with a payload, on both sides;
  - global requests can be sent with any name, and the reply payload is returned, failure
    payloads included (RFC 4254 defines none for failure, but Go's `x/crypto/ssh` sends one).

  Defaults keep stock behaviour.
- **05:** an optional server hook that signs the exchange hash instead of russh's own signing, for
  keys held elsewhere or prepared once. If it is unset, or returns `None`, nothing changes.

**API compatibility, for the reviewers.**

- **04:** `ChannelType::Unknown` gains a `data` field, which breaks exhaustive `Unknown { typ }`
  patterns. New `Handler` methods have defaults.
- **05:** `server::Config` gains a public field. The struct is not `#[non_exhaustive]`, so
  struct-literal users need `..Default::default()`.

Both are breaking changes within russh's 0.x minor series. Upstream decides whether that waits for
0.66.

## How the series was validated

In a scratch repository with pristine russh 0.65.4 (as vendored in chisel-rs commit `68b6f45`) and
upstream's layout:

- each series applies alone (`git am`) on v0.65.4;
- all five merge together without conflicts;
- `cargo test --no-fail-fast` in `russh/` passed on every series and on the combination:
  - **270 passed** with everything applied, against 268 on pristine 0.65.4 (series 04 adds two
    tests);
  - `tests/test_host_key_signer.rs` passes (2 tests). It was run with an explicit `[[test]]` entry,
    because the crates.io manifest has `autotests = false`; upstream's repository manifest
    discovers it.
- The only failures, identical on pristine 0.65.4, are environmental: `russh_matches_openssh`
  needs `/usr/sbin/sshd`, and the `keys::load_public_key` doctest reads `../files/id_ed25519.pub`,
  which exists in upstream's repository but not in the crates.io package.

## Checklist before submitting (maintainer)

1. Clone `Eugeny/russh`, branch from `main`, and `git am -3 docs/russh-upstream/<series>/*.patch`.
   Resolve the conflicts in the three files `main` changed since v0.65.4.
2. Set yourself as the author (`git rebase -x 'git commit --amend --no-edit --reset-author' main`);
   the patches carry a placeholder `chisel <chisel@localhost>`.
3. Add the missing tests from the table, then run `cargo fmt` (upstream's `rustfmt.toml`) and
   `cargo test` from the repository root.
4. Open one PR per series, smallest first (01, 02, 03), then 05, then 04 (the largest, and the one
   with API changes). Link the chisel-rs use case in each.
5. When a series is released upstream, move `vendor/russh` to that release, drop the matching
   entries from `CHISEL_PATCHES.md`, and keep the chisel-rs tests that drove them.
